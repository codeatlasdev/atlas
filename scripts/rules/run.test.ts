// `bun run rules` on a scratch repository: a seeded violation is red with the fix in the message, what was already there
// stays allowed, and neither it nor the limits can grow.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const REPO = join(import.meta.dir, "../..");
const lines = (n: number) => "// x\n".repeat(n);
const fn = (name: string, n: number) => `pub fn ${name}() {\n${"    a();\n".repeat(n - 2)}}\n`;
let root: string;

const write = (file: string, text: string) => {
	mkdirSync(dirname(join(root, file)), { recursive: true });
	writeFileSync(join(root, file), text);
};
const git = (...args: string[]) => Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: root });

function rules() {
	const env = { ...process.env, GITHUB_ACTIONS: "false", ATLAS_BASE: "" };
	const r = Bun.spawnSync(["bun", join(REPO, "scripts/rules/run.ts"), "--root", root], { env });
	return { code: r.exitCode, out: `${r.stdout}${r.stderr}` };
}

beforeAll(() => {
	root = mkdtempSync(join(tmpdir(), "rules-test-"));
	cpSync(join(REPO, "sgconfig.yml"), join(root, "sgconfig.yml"));
	cpSync(join(REPO, "scripts/rules"), join(root, "scripts/rules"), { recursive: true });
	write("crates/a/src/old.rs", `${fn("long_one", 120)}fn p() { unsafe { libc::geteuid() }; }\n${lines(1000)}`);
	write("apps/mobile/lib/a.dart", "const a = 1;\n");
	git("init", "-q", "-b", "main");
	git("add", "-A");
	git("commit", "-qm", "base");
	git("checkout", "-qb", "topic");
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

/** Runs the rules with `files` changed, then puts the tree back. */
function changed(files: Record<string, string>) {
	for (const [f, text] of Object.entries(files)) write(f, text);
	const r = rules();
	git("checkout", "-q", ".");
	git("clean", "-qfd");
	return r;
}

describe("bun run rules", () => {
	test("an edit of a file with old offenders passes while none grows", () => {
		const r = changed({ "crates/a/src/old.rs": `${fn("long_one", 120)}fn p() { unsafe { libc::geteuid() }; }\nfn q() {}\n${lines(998)}` });
		expect(r.out).toContain("✓ rules");
		expect(r.code).toBe(0);
	});

	test.each([
		["a new rule hit", "crates/a/src/new.rs", "fn p() { unsafe { libc::geteuid() }; }\n", "[libc-outside-sys] libc/nix outside the platform layer: add or use"],
		["a new file over the limit", "crates/a/src/new.rs", lines(1001), "[file-length] 1001 lines, 1 over the limit of 1000: move code"],
		["a new long function", "crates/a/src/new.rs", fn("fresh", 101), "fresh: 101 lines, 1 over the limit of 100: split it"],
		["a long Dart method", "apps/mobile/lib/b.dart", `class B {\n  void go() {\n${"    a();\n".repeat(100)}  }\n}\n`, "go: 102 lines, 2 over the limit of 100"],
		["a timer in a component's event handler", "apps/desktop/src/lib/a.svelte", '<p>x</p>\n<button onclick={() => setInterval(tick, 1000)}>go</button>\n', "apps/desktop/src/lib/a.svelte:2: [raw-set-interval]"],
		["an icon as a child of a kit Button", "apps/desktop/src/lib/b.svelte", '<script lang="ts">\n  import { ArrowLeft } from "@lucide/svelte";\n</script>\n<Button leading={back}><ArrowLeft /></Button>\n<Button><ArrowLeft size={14} />\n  {label}</Button>\n', "apps/desktop/src/lib/b.svelte:5: [button-icon-child]"],
		["an icon as a child of a menu item", "apps/desktop/src/lib/c.svelte", '<script lang="ts">\n  import { Code } from "@lucide/svelte";\n</script>\n<DropdownMenuItem>{#snippet icon()}<Code />{/snippet}{label}</DropdownMenuItem>\n<DropdownMenuItem><Code />{label}</DropdownMenuItem>\n<TabsTrigger><Code /></TabsTrigger>\n', "apps/desktop/src/lib/c.svelte:5: [button-icon-child]"],
		["an agent list in a component's markup", "apps/desktop/src/lib/a.svelte", '<script lang="ts">\n  let n = 0;\n</script>\n{#each ["omp", "claude"] as id}<b>{id}</b>{/each}\n', "apps/desktop/src/lib/a.svelte:4: [agent-id-list-ts]"],
		["a suppression without a reason", "crates/a/src/new.rs", "fn p() {\n    // ast-grep-ignore: libc-outside-sys\n    unsafe { libc::geteuid() };\n}\n", "[ignore-without-reason-rust]"],
		["a Dart agent list", "apps/mobile/lib/b.dart", "const a = ['omp', 'claude'];\n", "[agent-id-list-dart]"],
		["a suppression that suppresses nothing", "crates/a/src/new.rs", "// ast-grep-ignore: libc-outside-sys\nfn f() {}\n", "unused-suppression"],
		["a new empty state with only an icon", "apps/desktop/src/lib/a.svelte", '<div>\n  <EmptyState icon={Bot} title="x">\n    {#snippet actions()}<b>go</b>{/snippet}\n  </EmptyState>\n</div>\n', "apps/desktop/src/lib/a.svelte:2: [empty-state-art]"],
	])("%s is red and says how to fix it", (_what, file, text, message) => {
		const r = changed({ [file]: text });
		expect(r.out).toContain(message);
		expect(r.code).toBe(1);
	});

	test.each([
		["a picture", '<EmptyState title="x">\n  {#snippet art()}<Art scene="no-output" />{/snippet}\n</EmptyState>\n'],
		["a named exemption", '<!-- art: none, a spinner is the picture here -->\n<EmptyState title="x" />\n'],
	])("an empty state with %s passes", (_what, text) => {
		const r = changed({ "apps/desktop/src/lib/a.svelte": text });
		expect(r.out).toContain("✓ rules");
	});

	test("a suppression with its reason passes", () => {
		const r = changed({ "crates/a/src/new.rs": "fn p() {\n    // the reason\n    // ast-grep-ignore: libc-outside-sys\n    unsafe { libc::geteuid() };\n}\n" });
		expect(r.code).toBe(0);
	});

	test("fixing one old hit does not buy a different one elsewhere", () => {
		const r = changed({ "crates/a/src/old.rs": `${fn("long_one", 120)}\n${lines(999)}`, "crates/a/src/new.rs": "fn p() { unsafe { libc::getuid() }; }\n" });
		expect(r.out).toContain("crates/a/src/new.rs:1: [libc-outside-sys]");
		expect(r.code).toBe(1);
	});

	test("a long function moved to another file is not new", () => {
		const r = changed({ "crates/a/src/old.rs": lines(10), "crates/a/src/moved.rs": fn("long_one", 120) });
		expect(r.code).toBe(0);
	});

	test("a new long function is named by its own file, not by an old one of the same name", () => {
		const r = changed({ "crates/a/src/old.rs": `${fn("long_one", 120)}fn p() { unsafe { libc::geteuid() }; }\nfn q() {}\n${lines(998)}`, "crates/a/src/new.rs": fn("long_one", 125) });
		expect(r.out).toContain("crates/a/src/new.rs:1: [function-length] long_one: 125 lines");
		expect(r.out).not.toContain("old.rs");
		expect(r.code).toBe(1);
	});

	// Already over at the merge base: old.rs has 1121 lines and `long_one` 120.
	const old = (body: number, extra: number) => `${fn("long_one", body)}fn p() { unsafe { libc::geteuid() }; }\n${lines(1000 + extra - (body - 120))}`;
	test.each([
		["an old long file grows by the tolerance", old(120, 50), 0, ""],
		["an old long file grows past it", old(120, 51), 1, "[file-length] 1172 lines, 172 over the limit of 1000; it had 1121 and may grow 50 in one change, this one adds 51"],
		["an old long function grows by the tolerance", old(130, 0), 0, ""],
		["an old long function grows past it", old(131, 0), 1, "long_one: 131 lines, 31 over the limit of 100; it had 120 and may grow 10 in one change, this one adds 11"],
	])("%s", (_what, text, code, message) => {
		const r = changed({ "crates/a/src/old.rs": text });
		expect(r.out).toContain(message);
		expect(r.code).toBe(code);
	});

	test("a raised limit fails the gate", () => {
		const r = changed({ "scripts/rules/limits.json": '{"grow":{"file":50,"function":10},"file":{"rust":9000,"ts":800,"svelte":800,"dart":800,"script":800},"function":{"rust":100,"ts":80,"svelte":60,"dart":100,"script":100}}' });
		expect(r.out).toContain("[limit-raised] file.rust was 1000, is 9000");
		expect(r.code).toBe(1);
	});
});
