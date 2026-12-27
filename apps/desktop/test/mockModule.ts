// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * `mock.module` for the file that calls it, undone when the file ends.
 *
 * `bun test src` runs every file in ONE process and `mock.module` is process-wide: a file that stubs an app module
 * (`#lib/api.ts`, a store, `projects.ts`…) left the stub in place for every file after it, which then imported the stub
 * instead of the module it tests (#857: `workspacePersist.test.ts` stubbed the errors store and `hostErrors.test.ts`
 * saw no toasts; green alone and under `--parallel`, which isolates files).
 *
 * The first call for a module in the run takes the REAL module (nothing else mocks it: this module is the only door,
 * `src/lib/mockIsolation.test.ts` keeps it so) and remembers it; `afterAll` puts that one back, so a stub never outlives
 * its file and never becomes the next file's "real" module. A module that cannot load under bun (the theme store reads
 * Vite-only `import.meta.glob`, and so does everything that imports it: the preferences store, `ProjectIcon`) has nothing
 * to put back: pass `{ real: false }`, its stub stays, which is what every later file would get from a failed import
 * anyway. (The import cannot be tried and ignored: Bun reports the failed module as an error of the run.)
 *
 * Two limits of Bun's `mock.module` to design stubs around: a module that first loads while a stub is up keeps the stub's
 * exports for the rest of the run, so a stub of a module with shared state (`api`, `git`) spreads the real module and
 * replaces only what the test needs; and the Tauri API has its own switch, `tauriMock` (test/tauri.ts).
 *
 * `specifier` is a package name, an `#lib/*` import or an absolute path (`resolve(import.meta.dir, "../x.ts")`).
 */
import { afterAll, mock } from "bun:test";

const baseline = new Map<string, Record<string, unknown>>();

// The kit's real entry, taken as a separate instance (`?real`) the first time a file stubs it, BEFORE the stub exists: a
// `mock.module` over a module that is already loaded rewrites its exports in place, and the kit's are re-exports, so
// the components themselves would become the stubs. Under a file that stubs `document` or the runes by hand (hostCall,
// workspace) the real kit throws at import (it builds its stores then): such a first file has nothing to put back, and
// once a stub is up there is no real one to take, so the kit is tried once.
const KIT = Bun.resolveSync("@codeatlasdev/ui", import.meta.dir);
let kitTried = false;
async function seedKit() {
	if (kitTried) return;
	kitTried = true;
	try {
		baseline.set(KIT, { ...(await import(`${KIT}?real`)) });
	} catch {}
}

/**
 * The kit's real exports as they were before any stub of it, or undefined when the kit cannot load under the file's
 * stubs. A component the kit already loaded is rewritten in place into the stub by `mock.module` over the entry (its
 * exports are re-exports of the component modules), so a real component asked for after a stub must come from here.
 */
export async function realKitExports() {
	await seedKit();
	return baseline.get(KIT);
}

const put = (specifier: string, file: string, f: () => unknown) => {
	mock.module(specifier, f);
	// By the resolved path too: a stub keyed by the alias is not what a relative `import("./x.ts")` of the same file gets.
	// Not the kit's: its own components import its entry by path and must keep the real one.
	if (file !== KIT) mock.module(file, f);
};

/** Stub the kit for the calling file; the real one comes back when the file ends (when it could be taken). */
export async function stubKit(factory: () => unknown) {
	await seedKit();
	put("@codeatlasdev/ui", KIT, factory);
	if (baseline.has(KIT)) afterAll(() => put("@codeatlasdev/ui", KIT, () => baseline.get(KIT)));
}

export async function mockModule(specifier: string, factory: () => unknown, { real: restore = true } = {}) {
	// SvelteKit's `$app/*` exists only under Vite: nothing to resolve, and nothing to put back.
	const file = specifier.startsWith("$app/") ? specifier : Bun.resolveSync(specifier, import.meta.dir);
	if (file === KIT) await seedKit();
	else if (restore && !baseline.has(file)) baseline.set(file, { ...(await import(file)) });
	put(specifier, file, factory);
	if (restore && baseline.has(file)) afterAll(() => put(specifier, file, () => baseline.get(file)));
}
