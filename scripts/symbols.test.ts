// The macOS symbols of 1.5.0-alpha.32 and .33 were 375 bytes: cargo leaves the .dSYM next to a binary as a link into its own
// build directory, and the archive held the link. A crash report of those releases has no function and no line, and
// nothing said so. release.yml runs this check on what it is about to publish; here it judges what Apple's tools make.
import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const run = (cmd: string[], cwd: string) => {
	const r = Bun.spawnSync(cmd, { cwd });
	return { code: r.exitCode, err: r.stderr.toString() };
};
const verify = (dir: string) => run([process.execPath, join(import.meta.dir, "symbols.ts"), "verify-dsym", join(dir, "app")], dir);

/** A release directory as cargo leaves it: the binary, and a link to its .dSYM somewhere else. */
function built(source = "int main(void) { return 0; }") {
	const dir = mkdtempSync(join(tmpdir(), "dsym-"));
	mkdirSync(join(dir, "release"));
	mkdirSync(join(dir, "deps"));
	writeFileSync(join(dir, "app.c"), source);
	expect(run(["clang", "-g", "-o", "release/app", "app.c"], dir).code).toBe(0);
	renameSync(join(dir, "release/app.dSYM"), join(dir, "deps/app.dSYM"));
	symlinkSync(join(dir, "deps/app.dSYM"), join(dir, "release/app.dSYM"));
	return dir;
}
/** The archive unpacked on another machine, where cargo's build directory is not. */
function elsewhere(dir: string, flags: string) {
	const there = mkdtempSync(join(tmpdir(), "dsym-there-"));
	expect(run(["tar", flags, join(there, "a.tgz"), "app", "app.dSYM"], join(dir, "release")).code).toBe(0);
	run(["rm", "-rf", join(dir, "deps")], dir);
	expect(run(["tar", "xzf", "a.tgz"], there).code).toBe(0);
	return there;
}

describe.skipIf(process.platform !== "darwin")("symbols.ts verify-dsym", () => {
	test("the symbols that travelled with their binary pass", () => {
		expect(verify(elsewhere(built(), "czhf"))).toEqual({ code: 0, err: "" });
	});

	test("a link to another machine's directory is no symbols", () => {
		const r = verify(elsewhere(built(), "czf"));
		expect(r.code).toBe(1);
		expect(r.err).toContain("app.dSYM");
	});

	test("the symbols of another build are refused", () => {
		const [dir, other] = [built(), built("int main(void) { return 7; }")];
		run(["rm", "app.dSYM"], join(dir, "release"));
		symlinkSync(join(other, "deps/app.dSYM"), join(dir, "release/app.dSYM"));
		expect(verify(join(dir, "release")).code).toBe(1);
	});
});
