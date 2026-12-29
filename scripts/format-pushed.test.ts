import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { killedOn } from "./lib/signal-shim.ts";

const SCRIPT = join(import.meta.dir, "format-pushed.ts");
const NONE = "0".repeat(40);
const TS = "apps/desktop/src/lib/a.ts";
let repo: string;

function git(...args: string[]): string {
	const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: repo });
	if (r.exitCode !== 0) throw new Error(r.stderr.toString());
	return r.stdout.toString().trim();
}
function put(path: string, text: string) {
	mkdirSync(dirname(join(repo, path)), { recursive: true });
	writeFileSync(join(repo, path), text);
}
function commit(path: string, text: string): string {
	put(path, text);
	git("add", path);
	git("commit", "-qm", "c");
	return git("rev-parse", "HEAD");
}
/** What git's pre-push hook hands over: `<local ref> <local sha> <remote ref> <remote sha>`. */
function push(local: string, remote: string, PATH = process.env.PATH!) {
	const r = Bun.spawnSync([process.execPath, SCRIPT], { cwd: repo, env: { ...process.env, PATH }, stdin: Buffer.from(`refs/heads/x ${local} refs/heads/x ${remote}\n`) });
	return { code: r.exitCode, err: r.stderr.toString() };
}

beforeAll(() => {
	repo = mkdtempSync(join(tmpdir(), "format-pushed-"));
	git("init", "-q", "-b", "main");
	commit("README.md", "x\n");
	git("update-ref", "refs/remotes/origin/main", "HEAD");
});
afterAll(() => rmSync(repo, { recursive: true, force: true }));

describe("a push is refused over the format of what it sends", () => {
	test("the commit is judged, not the working tree, and the message has the command that fixes it", () => {
		const bad = commit(TS, "export const a = {b:1}\n");
		put(TS, "export const a = { b: 1 };\n");
		const r = push(bad, NONE);
		expect(r.code).toBe(1);
		expect(r.err).toContain("cd apps/desktop && bun fmt src/lib/a.ts\n");
		// Fixed and committed, the same branch goes through; the bad commit in between does not matter.
		git("add", TS);
		git("commit", "-qm", "fix");
		expect(push(git("rev-parse", "HEAD"), NONE).code).toBe(0);
	});

	test("a Svelte component is judged by the desktop's own options, also beside a file that does not parse", () => {
		const before = git("rev-parse", "HEAD");
		const long = `\t<p title="${"x".repeat(70)}">{a}</p>\n`; // over 80 columns, under the desktop's 110
		commit("apps/desktop/src/lib/broken.ts", "let = =\n");
		const good = commit("apps/desktop/src/lib/C.svelte", `<script lang="ts">\n\tlet a = 1;\n</script>\n\n<div>\n${long}</div>\n`);
		expect(push(good, before)).toEqual({ code: 0, err: "" });
		const bad = commit("apps/desktop/src/lib/C.svelte", `<script lang="ts">\n  let a = 1;\n</script>\n\n<div>\n${long}</div>\n`);
		expect(push(bad, before).err).toContain("bun fmt src/lib/C.svelte\n");
		git("rm", "-q", "apps/desktop/src/lib/broken.ts", "apps/desktop/src/lib/C.svelte");
		git("commit", "-qm", "rm");
	});

	test("Rust files are judged with rustfmt", () => {
		const before = git("rev-parse", "HEAD");
		const r = push(commit("crates/x/src/a.rs", "mod gone;\nfn  main( ) {}\n"), before);
		expect(r.code).toBe(1);
		expect(r.err).toContain("cargo fmt --all");
		expect(push(commit("crates/x/src/a.rs", "mod gone;\nfn main() {}\n"), before).code).toBe(0);
	});

	test("a crate outside the workspace, which `cargo fmt --all` never reaches, is not judged", () => {
		const before = git("rev-parse", "HEAD");
		// Edition 2021 sorts these the other way round.
		const sha = commit("apps/mobile/native/src/api.rs", "use iroh::endpoint::{presets, Connection};\n");
		expect(push(sha, before)).toEqual({ code: 0, err: "" });
	});

	test("only what this push adds is judged: files already on the remote, ignored ones and deleted ones are not", () => {
		const old = commit("apps/desktop/src/lib/old.ts", "export const o = {b:1}\n");
		const next = commit("apps/desktop/src/lib/__fixtures__/f.json", '{"a":[1,\n2]}\n');
		expect(push(next, old)).toEqual({ code: 0, err: "" });
		git("rm", "-q", "apps/desktop/src/lib/old.ts");
		git("commit", "-qm", "rm");
		expect(push(git("rev-parse", "HEAD"), next).code).toBe(0);
		expect(push(NONE, next).code).toBe(0);
	});
});

describe.skipIf(process.platform === "win32")("a check that a signal killed is not a pass", () => {
	for (const [program, arg] of [["git", "diff"], ["rustfmt", "--edition"]] as const) {
		test(program, () => {
			const before = git("rev-parse", "HEAD");
			const sha = commit(`crates/${program}.rs`, "fn main() {}\n");
			const r = push(sha, before, killedOn(repo, program, arg));
			expect(r.code).not.toBe(0);
			expect(r.err).toContain(program);
		});
	}
});
