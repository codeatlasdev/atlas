// Which tests `check:changed` runs for a change (changed-tests.ts): the changed module's and its callers', not the
// whole suites.
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { nextestArgs, relatedTests } from "./changed-tests.ts";
import { plan } from "./checks/plan.ts";

describe("nextestArgs", () => {
	const sources = new Map([
		["crates/atlas-host/src/lib.rs", "mod pty; pub use pty::Pty;"],
		["crates/atlas-host/src/pty/mod.rs", ""],
		["crates/atlas-host/src/server/mod.rs", "use crate::pty::Pty;"],
		["crates/atlas-host/src/git.rs", "fn pty_like() {}"],
		["crates/atlas-cli/src/commands/shell.rs", "atlas_host::pty::open();"],
	]);
	const of = (...files: string[]) => nextestArgs(files, sources);

	test("a module: its tests and those of the modules that name it, in any crate; not the whole crate", () => {
		expect(of("crates/atlas-host/src/pty/mod.rs")).toEqual({
			packages: ["atlas-cli", "atlas-host"],
			filter: "(package(=atlas-cli) & test(/^commands::shell(::|$)/)) | (package(=atlas-host) & test(/^pty(::|$)/)) | (package(=atlas-host) & test(/^server(::|$)/))",
		});
	});

	test("an integration test runs itself; a root or a manifest runs its crate", () => {
		expect(of("crates/atlas-cli/tests/heavy.rs").filter).toBe("(package(=atlas-cli) & binary(=heavy))");
		expect(of("crates/atlas-cli/tests/hostd/keeper.rs").filter).toBe("(package(=atlas-cli) & binary(=hostd) & test(/^keeper(::|$)/))");
		expect(of("crates/atlas-host/src/lib.rs").filter).toBe("package(=atlas-host)");
		expect(of("crates/atlas-host/Cargo.toml").filter).toBe("package(=atlas-host)");
	});
});

describe("relatedTests", () => {
	const repo = mkdtempSync(join(tmpdir(), "changed-tests-"));
	afterAll(() => rmSync(repo, { recursive: true, force: true }));
	const app = join(repo, "apps/desktop");
	const put = (file: string, text: string) => {
		mkdirSync(dirname(join(app, file)), { recursive: true });
		writeFileSync(join(app, file), text);
		return join(app, file);
	};
	put("src/lib/Card.svelte", "<p/>");
	put("src/lib/Board.svelte", '<script>import Card from "./Card.svelte";</script>');
	put("src/lib/fixture.json", "{}");
	const tests = [
		put("src/lib/board.test.ts", 'import B from "#lib/Board.svelte";'),
		put("src/lib/other.test.ts", 'import { test } from "bun:test";'),
		put("src/lib/reads.test.ts", 'readFileSync("fixture.json");'),
	];
	const related = (...files: string[]) => relatedTests(app, repo, tests, files).map((t) => t.slice(app.length + 1).replaceAll("\\", "/"));

	test("a component: the tests that reach it through what renders it", () => {
		expect(related("apps/desktop/src/lib/Card.svelte")).toEqual(["src/lib/board.test.ts"]);
	});

	test("a data file a test reads by name", () => {
		expect(related("apps/desktop/src/lib/fixture.json")).toEqual(["src/lib/reads.test.ts"]);
	});
});

describe("the changed plan", () => {
	const cmds = (files: string[] | undefined) => plan(files, { "atlas-host": [] }).commands.map((c) => c.cmd);

	test("one component or one hostd module: no whole suite", () => {
		expect(cmds(["apps/desktop/src/lib/A (1).svelte"])).toContain("bun scripts/changed-tests.ts desktop 'apps/desktop/src/lib/A (1).svelte'");
		const rust = cmds(["crates/atlas-host/src/git.rs"]);
		expect(rust).toContain("bun scripts/changed-tests.ts rust 'crates/atlas-host/src/git.rs'");
		expect(rust).not.toContain("bun run hostd:faults --short");
	});

	test("the whole gate still runs the whole suites", () => {
		expect(cmds(undefined)).toContain("bun run desktop:check");
		expect(cmds(undefined)).toContain("cargo nextest run --workspace --locked --no-fail-fast");
	});
});
