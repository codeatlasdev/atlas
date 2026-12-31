// The tools that build and pack a release are binaries downloaded from their projects: only the bytes that were pinned may
// run, and a version bump without its checksums must stop with the command that prints them.
import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assetOf, sha256, TOOLS, unpack } from "./release-tools";
import { TAURI_CLI_VERSION } from "./setup";

function archive() {
	const dir = mkdtempSync(join(tmpdir(), "tool-"));
	mkdirSync(join(dir, "cargo-x-1.0"));
	writeFileSync(join(dir, "cargo-x-1.0", "cargo-x"), "#!/bin/sh\necho x\n");
	const r = Bun.spawnSync(["tar", "czf", "x.tar.gz", "cargo-x-1.0"], { cwd: dir });
	expect(r.exitCode).toBe(0);
	return { bytes: new Uint8Array(readFileSync(join(dir, "x.tar.gz"))), bin: join(dir, "bin") };
}

describe("release tools", () => {
	test("the pinned bytes are installed, runnable, from a directory inside the archive", () => {
		const { bytes, bin } = archive();
		const path = unpack(bytes, "x.tar.gz", sha256(bytes), "cargo-x", bin);
		expect(readFileSync(path, "utf8")).toContain("echo x");
		if (process.platform !== "win32") expect(statSync(path).mode & 0o111).toBe(0o111);
	});

	test("one other byte installs nothing", () => {
		const { bytes, bin } = archive();
		const pinned = sha256(bytes);
		bytes[bytes.length - 1]! ^= 1;
		expect(() => unpack(bytes, "x.tar.gz", pinned, "cargo-x", bin)).toThrow(/sha256/);
		expect(existsSync(bin)).toBe(false);
	});

	test("the tauri-cli of a release is the one scripts/setup.ts pins, on both machines that build it", () => {
		expect(TOOLS["cargo-tauri"]!.version).toBe(TAURI_CLI_VERSION);
		for (const host of ["darwin-arm64", "linux-x64"]) expect(assetOf("cargo-tauri", host).url).toContain(`tauri-cli-v${TAURI_CLI_VERSION}/`);
		expect(() => assetOf("cargo-tauri", "win32-x64")).toThrow(/no pinned binary/);
	});
});
