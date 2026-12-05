// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { Glob } from "bun";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../test/tauri.ts";

// After `test/tauri.ts`, which puts the delegating exports in place: a static import would run first and keep the real ones.
const { invoke } = await import("@tauri-apps/api/core");
const { listen } = await import("@tauri-apps/api/event");

/**
 * #857: `bun test src` runs every file in one process and a module graph is linked once, so a store that an earlier file
 * imported kept the `invoke` of the earlier file's `mock.module` and the later file's fake never saw a call (31 false
 * failures in a plain run, green alone and under `--parallel`). The Tauri API is mocked once (test/tauri.ts) with
 * exports that delegate to the fake the running file installed through `tauriMock`; every other module goes through
 * `mockModule`, which puts the real module back when the file ends (`workspacePersist.test.ts` once left a stub errors
 * store behind that `hostErrors.test.ts` then imported).
 */

test("a fake installed after a module imported `invoke` still receives its calls", async () => {
	const seen = [];
	tauriMock("@tauri-apps/api/core", () => ({ invoke: async (cmd) => void seen.push(cmd) }));
	await invoke("first");
	tauriMock("@tauri-apps/api/core", () => ({ invoke: async (cmd) => void seen.push(`again:${cmd}`) }));
	await invoke("second");
	expect(seen).toEqual(["first", "again:second"]);
});

test("a fake that provides one name keeps the real module's other exports, and a module without a fake gets defaults", async () => {
	const core = await import("@tauri-apps/api/core");
	expect(typeof core.convertFileSrc).toBe("function");
	expect(typeof core.Channel).toBe("function");
	expect(await listen("anything", () => {})).toBeInstanceOf(Function);
});

test("no test file calls `mock.module` itself: it outlives the file and is not seen by modules an earlier file linked", () => {
	const src = join(import.meta.dir, "..");
	const offenders = [];
	for (const f of new Glob("**/*.test.ts").scanSync(src)) {
		if (f === "lib/mockIsolation.test.ts") continue;
		readFileSync(join(src, f), "utf8")
			.split("\n")
			.forEach((line, i) => {
				if (/(?<![\w.])mock\.module\(/.test(line)) offenders.push(`${f}:${i + 1}`);
			});
	}
	expect(
		offenders,
		"use `tauriMock(specifier, factory)` (test/tauri.ts) for @tauri-apps/api/* and `mockModule(specifier, factory)` (test/mockModule.ts) for everything else",
	).toEqual([]);
});
