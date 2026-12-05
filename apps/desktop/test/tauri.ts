// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The one mock of the Tauri JS API (`core`, `event`, `window`) for every test file.
 *
 * Why it is not a `mock.module` per file: `bun test src` runs every file in ONE process, and Bun links a module graph
 * once. A store (`errors.svelte.ts`, `hostCall`, `crew`…) that an earlier file imported keeps the `invoke` of the mock
 * that was current THEN; a later file's own `mock.module("@tauri-apps/api/core")` does not rebind it, so the later
 * file's fake never sees a call (#857: 31 tests failed in a plain `bun test src`, green alone and under `--parallel`).
 *
 * So the specifiers are mocked ONCE, here (the first file that imports this module does it), with exports that delegate to whatever fake the
 * running file installed. A file installs its fake with `tauriMock(specifier, factory)` (same arguments as the
 * `mock.module` it replaces) and gets the defaults back when the file ends, so no fake outlives the file that wrote it.
 * A name the fake does not provide is the real one's. `src/lib/mockIsolation.test.ts` refuses a direct `mock.module`
 * of these specifiers.
 */
import { afterAll, mock } from "bun:test";

export const TAURI_SPECIFIERS = [
	"@tauri-apps/api/core",
	"@tauri-apps/api/event",
	"@tauri-apps/api/window",
] as const;
type Specifier = (typeof TAURI_SPECIFIERS)[number];

const real: Record<string, Record<string, unknown>> = {};
// The current fake per specifier: its factory, run on first use (a factory may name `const`s declared after it).
const current: Record<
	string,
	{ factory: () => Record<string, unknown>; value?: Record<string, unknown> } | undefined
> = {};

const pick = (specifier: string, name: string) => {
	const fake = current[specifier];
	if (fake) {
		fake.value ??= fake.factory();
		if (name in fake.value) return fake.value[name];
	}
	return defaults[specifier]?.[name] ?? real[specifier][name];
};

// What a file that installs nothing gets: a host that answers `null` and an event bus that never fires.
const defaults: Record<string, Record<string, unknown>> = {
	"@tauri-apps/api/core": { invoke: async () => null },
	"@tauri-apps/api/event": { listen: async () => () => {} },
	"@tauri-apps/api/window": { getCurrentWindow: () => ({}) },
};

for (const specifier of TAURI_SPECIFIERS) {
	real[specifier] = { ...(await import(specifier)) };
	const exports: Record<string, unknown> = {};
	for (const [name, value] of Object.entries(real[specifier])) {
		// A function (or class) export delegates at call time; anything else (enums, constants) stays the real one.
		exports[name] =
			typeof value === "function"
				? function (this: unknown, ...args: unknown[]) {
						const impl = pick(specifier, name);
						return new.target ? new impl(...args) : impl.apply(this, args);
					}
				: value;
	}
	mock.module(specifier, () => exports);
}

/** Install the fake of one Tauri module for the file that calls this; the defaults return when the file ends. */
export function tauriMock(specifier: Specifier, factory: () => Record<string, unknown>) {
	if (!TAURI_SPECIFIERS.includes(specifier)) throw new Error(`tauriMock: ${specifier} is not a Tauri module`);
	current[specifier] = { factory };
	afterAll(() => {
		current[specifier] = undefined;
	});
}
