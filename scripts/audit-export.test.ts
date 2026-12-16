// The audit export (R14, #711) verified by hand on "another machine": no atlas, only `ssh-keygen`, `sha256sum` and `jq`.
// The export is written by the real Rust exporter from a fixed key (testdata/audit, `UPDATE_FIXTURES=1 cargo test -p
// atlas-host crew::audit::chain_tests`); the commands run here are the ones docs/crew.md documents, read from it, so
// the docs cannot drift from what works.
import { describe, expect, test } from "bun:test";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const posix = process.platform !== "win32";

/** The shell block under "Verify an export on another machine" in docs/crew.md. */
function documentedCommands(): string {
	const doc = readFileSync(join(root, "docs/crew.md"), "utf8");
	const at = doc.indexOf("**Verify an export on another machine**");
	expect(at).toBeGreaterThan(0);
	const m = /```sh\n([\s\S]*?)```/.exec(doc.slice(at));
	expect(m).not.toBeNull();
	return m![1].split("\n").map((l) => l.replace(/^ {2}/, "")).join("\n");
}

/** A directory with the export, its allowed_signers and (macOS has no sha256sum) a shim for it. */
function workdir(edit?: (text: string) => string) {
	const dir = mkdtempSync(join(tmpdir(), "audit-export-"));
	const text = readFileSync(join(root, "testdata/audit/export.atlas-audit"), "utf8");
	writeFileSync(join(dir, "report.atlas-audit"), edit ? edit(text) : text);
	copyFileSync(join(root, "testdata/audit/allowed_signers"), join(dir, "allowed_signers"));
	const bin = join(dir, "bin");
	mkdirSync(bin);
	if (Bun.spawnSync(["sh", "-c", "command -v sha256sum"]).exitCode !== 0) {
		writeFileSync(join(bin, "sha256sum"), '#!/bin/sh\nexec shasum -a 256 "$@"\n');
		chmodSync(join(bin, "sha256sum"), 0o755);
	}
	writeFileSync(join(dir, "verify.sh"), `set -eu\n${documentedCommands()}\n`);
	return dir;
}

function run(dir: string) {
	const p = Bun.spawnSync(["bash", "verify.sh"], {
		cwd: dir,
		env: { ...process.env, SSH_AUTH_SOCK: undefined, PATH: `${join(dir, "bin")}:${process.env.PATH}` },
	});
	return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
}

describe.skipIf(!posix)("the documented offline verification", () => {
	test("an untouched export verifies: the signature, then the chain of the crew log", () => {
		const r = run(workdir());
		expect(r.code, r.err + r.out).toBe(0);
		expect(r.err + r.out).toContain("Good \"atlas-audit\" signature");
	});

	// Editing a line fails the signature (a byte of the body), and the chain loop names the line.
	test("an edited line fails verification, and the chain loop names the line it broke at", () => {
		const dir = workdir((t) => t.replace("crewmate_created", "crewmate_deleted"));
		const r = run(dir);
		expect(r.code).not.toBe(0);
		// The loop alone, on the edited body: the signature step is not what finds the line.
		const body = readFileSync(join(dir, "report.atlas-audit"), "utf8").split("-----BEGIN SSH SIGNATURE-----")[0];
		writeFileSync(join(dir, "body"), body);
		const loop = documentedCommands().split("\n").slice(3).join("\n");
		writeFileSync(join(dir, "loop.sh"), `set -u\n${loop}\n`);
		const l = Bun.spawnSync(["bash", "loop.sh"], {
			cwd: dir,
			env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}` },
		});
		expect(l.exitCode).not.toBe(0);
		expect(l.stdout.toString()).toMatch(/break before seq \d+/);
	});

	test("a changed signature fails the first command", () => {
		const r = run(workdir((t) => t.replace(/(BEGIN SSH SIGNATURE-----\n.{20})A/, "$1B")));
		expect(r.code).not.toBe(0);
	});
});
