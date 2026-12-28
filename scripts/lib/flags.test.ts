// `bun scripts/check-changed.ts --help` once ignored the flag and started the whole gate (2026-12-25).
import { expect, test } from "bun:test";
import { join } from "node:path";

const root = join(import.meta.dir, "../..");
const run = (script: string, args: string[], stdin = "") => {
	const p = Bun.spawnSync([process.execPath, join(root, "scripts", script), ...args], {
		cwd: root,
		timeout: 20_000,
		stdin: Buffer.from(stdin),
	});
	return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
};

// check-changed is told its files: the ones of the branch under test may leave `fmt` out of the plan.
test.each([
	{ script: "check.ts", from: [], stdin: "" },
	{ script: "check-changed.ts", from: ["--stdin"], stdin: "crates/atlas-core/src/lib.rs\n" },
])("$script: --help prints the usage and a flag it does not know is refused, running nothing", ({ script, from, stdin }) => {
	const help = run(script, ["--help"]);
	expect(help.code).toBe(0);
	expect(help.out).toStartWith("bun run check");
	expect(help.out).not.toContain("▶");
	const typo = run(script, ["--dryrun"]);
	expect(typo.code).toBe(2);
	expect(typo.err).toContain("--dryrun");
	expect(typo.out).toBe("");
	expect(run(script, [...from, "--dry-run", "--only", "fmt"], stdin).code).toBe(0);
}, 90_000);
