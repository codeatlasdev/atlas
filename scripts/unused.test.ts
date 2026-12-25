import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { introduced, type Tree, unused } from "./unused.ts";

const tree = (files: Record<string, string>): Tree => new Map(Object.entries(files));

describe("dead code is named", () => {
	test("a TS export nothing uses, and the file nothing imports", () => {
		const found = unused(
			tree({
				"apps/desktop/src/routes/+page.svelte": `<script>import { used } from "#lib/a.ts"; used();</script>`,
				"apps/desktop/src/lib/a.ts": "export const used = () => 1;\nexport const seededDead = 2;\n",
				"apps/desktop/src/lib/orphan.ts": "const x = 1;\n",
			}),
		);
		expect(found).toEqual(["apps/desktop/src/lib/orphan.ts: nothing imports or runs this file", "apps/desktop/src/lib/a.ts: export `seededDead` is used nowhere"]);
	});

	test("a Rust pub item nothing names, also when a comment does", () => {
		const found = unused(tree({ "crates/x/src/lib.rs": "pub fn live() {}\n/// Like [`seeded_dead`].\npub(crate) async fn seeded_dead() {}\nfn main() { live() }\n" }));
		expect(found).toEqual(["crates/x/src/lib.rs: `pub` item `seeded_dead` is used nowhere"]);
	});
});

test("what is used without a plain import is not dead", () => {
	const found = unused(
		tree({
			// import.meta.glob, with a `/*` in the pattern that is not a comment
			"site/src/components/Story.astro": `---\nconst arts = import.meta.glob<{ default: () => void }>("./art/*.astro");\n---`,
			"site/src/components/art/one.astro": "<p/>",
			"site/src/pages/index.astro": `---\nimport Story from "../components/Story.astro";\n---`,
			// a script a package.json runs, one with a shebang, and the modules they load
			"package.json": `{"scripts":{"gate":"bun scripts/gate.ts"}}`,
			"scripts/gate.ts": `import { a } from "./lib/a"; a();`,
			"scripts/tool.ts": "#!/usr/bin/env bun\n",
			"scripts/lib/a.ts": "export const a = () => 1;",
			// an export used only by a component's markup
			"apps/desktop/src/routes/+page.svelte": `<script>import B from "#lib/B.svelte"; import { label } from "#lib/label.ts";</script><B title={label}/>`,
			"apps/desktop/src/lib/B.svelte": "<p/>",
			"apps/desktop/src/lib/label.ts": "export const label = 'x';",
		}),
	);
	expect(found).toEqual([]);
});

const repo = mkdtempSync(join(tmpdir(), "atlas-unused-"));
afterAll(() => rmSync(repo, { recursive: true, force: true }));

test("against the merge base only what the change made dead is reported", () => {
	const git = (...args: string[]) =>
		expect(Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", ...args], { cwd: repo }).exitCode, args.join(" ")).toBe(0);
	const put = (path: string, text: string) => {
		mkdirSync(dirname(join(repo, path)), { recursive: true });
		writeFileSync(join(repo, path), text);
	};
	git("init", "-q", "-b", "main");
	put("crates/x/src/lib.rs", "pub fn old_dead() {}\npub fn was_used() {}\n");
	put("crates/x/src/main.rs", "fn main() { was_used() }\n");
	git("add", ".");
	git("commit", "-qm", "base");
	git("checkout", "-qb", "change");
	put("crates/x/src/main.rs", "fn main() {}\n");
	expect(introduced(repo, "main")).toEqual(["crates/x/src/lib.rs: `pub` item `was_used` is used nowhere"]);
});
