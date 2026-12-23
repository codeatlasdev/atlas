// Incident (#121): flipping the roles of two pager layers restyled every node of both (57 ms per 23k-node layer in the
// app, 286 ms for a switch with a 400-line diff in each of five spaces) because `inert` and `pointer-events` inherit.
// This runs the probe in a real Chromium against the real `SpaceLayer.svelte`, and against the design before the fix:
// the old one must be rejected (so the probe can fail), the current one must pass. Skipped where no Chromium exists.
import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { chromeArgs, findChrome } from "./headless-chrome.ts";

// Incident (2026-12-21): every gate run launched Chrome for Testing four times without these flags, and each launch put a
// macOS keychain password dialog ("Chromium Safe Storage") on the person's screen; "Always Allow" did not stick because the
// cache holds two Chromium revisions. A Chromium a script starts must never touch the login keychain, whatever it adds.
test("a script's Chromium never reads the login keychain", () => {
	const args = chromeArgs("/x/chrome", 9400, "/tmp/d", ["--window-size=1264,774", "about:blank"]);
	expect(args).toContain("--use-mock-keychain");
	expect(args).toContain("--password-store=basic");
	expect(args[0]).toBe("/x/chrome");
	expect(args).toContain("--user-data-dir=/tmp/d");
	expect(args.at(-1)).toBe("about:blank");
});

// Incident (#1415): `CHROME=/nonexistent`, used to keep a gate off the keychain, was truthy and ran the probe tests.
test("CHROME pointing at a missing file skips the probe instead of running and failing it", () => {
	const r = Bun.spawnSync([process.execPath, "test", import.meta.path, "-t", "role flip"], {
		env: { ...process.env, CHROME: "/nonexistent" },
		stdout: "pipe",
		stderr: "pipe",
	});
	expect(r.stderr.toString()).toMatch(/2 skip/);
	expect(r.exitCode).toBe(0);
});

test("the headless shell, which never opens the keychain, is preferred over Chrome for Testing", () => {
	const home = mkdtempSync(join(tmpdir(), "find-chrome-"));
	const cache = join(home, "Library/Caches/ms-playwright");
	const full = join(cache, "chromium-1/chrome-mac-arm64/C.app/Contents/MacOS/C");
	const shell = join(cache, "chromium_headless_shell-1/chrome-headless-shell-mac-arm64/chrome-headless-shell");
	try {
		expect(findChrome({ HOME: home })).toBeNull();
		for (const [file, expected] of [[full, full], [shell, shell]] as const) {
			mkdirSync(dirname(file), { recursive: true });
			writeFileSync(file, "");
			expect(findChrome({ HOME: home })).toBe(expected);
		}
		expect(findChrome({ HOME: home, CHROME: full })).toBe(full);
	} finally {
		rmSync(home, { recursive: true, force: true });
	}
});

const script = join(import.meta.dir, "pager-restyle-probe.ts");
const chrome = findChrome();

const before = join(import.meta.dir, "fixtures/space-layer-before-121.svelte");
const probe = (...args: string[]) => {
	const r = Bun.spawnSync(["bun", script, "--json", ...args], {
		stdout: "pipe",
		stderr: "pipe",
	});
	return {
		code: r.exitCode,
		out: r.stdout.toString(),
		err: r.stderr.toString(),
	};
};

describe.skipIf(!chrome)(
	"a role flip does not restyle the layer's contents",
	() => {
		test("the current SpaceLayer restyles a handful of elements, not the content", () => {
			const r = probe();
			expect(r.err).toBe("");
			expect(r.code).toBe(0);
			const report = JSON.parse(r.out.trim().split("\n").pop()!);
			expect(report.nodes).toBeGreaterThan(60_000); // three layers of ~23k nodes: the probe really mounted them
			expect(report.elementsRestyled).toBeLessThan(200);
		}, 60_000);

		test("the design before the fix (root `inert`, `pointer-events: none`, `contain: style`) is rejected", () => {
			const r = probe("--layer", before);
			expect(r.code).toBe(1);
			const report = JSON.parse(r.out.trim().split("\n").pop()!);
			expect(report.elementsRestyled).toBeGreaterThan(5_000);
			expect(r.err).toMatch(/elements restyled/);
		}, 60_000);
	},
);
