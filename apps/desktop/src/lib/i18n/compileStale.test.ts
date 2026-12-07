// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isStale } from "../../../scripts/paraglide.ts";

// #906: `.i18n` is now generated only by the process that holds the compile lock, and only when the output is stale.
// So staleness must see the catalogs themselves: an edited `i18n/messages/<area>/en.json` that the test preload did not
// notice would leave every test reading the old text.
test("an edited catalog or surface list makes the compiled messages stale; an older one does not", () => {
	const repo = mkdtempSync(join(tmpdir(), "atlas-i18n-"));
	const app = join(repo, "apps/desktop");
	const out = join(app, "src/lib/paraglide");
	mkdirSync(out, { recursive: true });
	mkdirSync(join(app, ".i18n"), { recursive: true });
	mkdirSync(join(app, "project.inlang"), { recursive: true });
	mkdirSync(join(repo, "i18n/messages/panel"), { recursive: true });
	const catalog = join(repo, "i18n/messages/panel/en.json");
	const surfaces = join(repo, "i18n/surfaces.json");
	for (const f of [catalog, surfaces, join(app, ".i18n/en.json"), join(app, "project.inlang/settings.json")])
		writeFileSync(f, "{}");
	writeFileSync(join(out, "messages.js"), "");
	writeFileSync(join(out, "runtime.js"), "");
	const at = (f: string, secs: number) => utimesSync(f, secs, secs);
	const dirs = { app, repo };
	for (const f of [catalog, surfaces, join(app, ".i18n/en.json"), join(app, "project.inlang/settings.json")])
		at(f, 1_000);
	at(join(out, "messages.js"), 2_000);
	expect(isStale(false, dirs)).toBe(false);

	at(catalog, 3_000);
	expect(isStale(false, dirs)).toBe(true);
	at(catalog, 1_000);
	at(surfaces, 3_000);
	expect(isStale(false, dirs)).toBe(true);
});
