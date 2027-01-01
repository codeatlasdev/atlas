// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, renameSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isStale } from "../../../scripts/paraglide.ts";

const at = (f: string, secs: number) => utimesSync(f, secs, secs);

/** Every file and folder under `dir`, and `dir` itself, set to `secs`. */
function age(dir: string, secs: number) {
	for (const e of readdirSync(dir, { withFileTypes: true })) {
		const p = join(dir, e.name);
		if (e.isDirectory()) age(p, secs);
		else at(p, secs);
	}
	at(dir, secs);
}

/** A repository whose messages were compiled after every source of them was written. */
function compiled() {
	const repo = mkdtempSync(join(tmpdir(), "atlas-i18n-"));
	const app = join(repo, "apps/desktop");
	const out = join(app, "src/lib/paraglide");
	for (const d of [
		out,
		join(app, ".i18n"),
		join(app, "project.inlang"),
		join(app, "src/lib/i18n"),
		join(repo, "i18n/messages/panel"),
		join(repo, "i18n/messages/crew"),
	])
		mkdirSync(d, { recursive: true });
	for (const f of [
		"i18n/messages/panel/en.json",
		"i18n/messages/crew/en.json",
		"i18n/surfaces.json",
		"apps/desktop/.i18n/en.json",
		"apps/desktop/project.inlang/settings.json",
	])
		writeFileSync(join(repo, f), "{}");
	writeFileSync(join(out, "messages.js"), "");
	writeFileSync(join(out, "runtime.js"), "");
	writeFileSync(join(app, "src/lib/i18n/messages.gen.ts"), "");
	age(repo, 1_000);
	at(join(out, "messages.js"), 2_000);
	return { app, repo };
}

// #906: `.i18n` is now generated only by the process that holds the compile lock, and only when the output is stale.
// So staleness must see the catalogs themselves: an edited `i18n/messages/<area>/en.json` that the test preload did not
// notice would leave every test reading the old text.
test("an edited catalog or surface list makes the compiled messages stale; an older one does not", () => {
	const dirs = compiled();
	const catalog = join(dirs.repo, "i18n/messages/panel/en.json");
	const surfaces = join(dirs.repo, "i18n/surfaces.json");
	expect(isStale(false, dirs)).toBe(false);

	at(catalog, 3_000);
	expect(isStale(false, dirs)).toBe(true);
	at(catalog, 1_000);
	at(surfaces, 3_000);
	expect(isStale(false, dirs)).toBe(true);
});

// Incident (2027-01-01): `ui:check` left a development compile, `svelte-kit sync` then took its catalog away, and the
// gate's suite failed on a file nobody would write again.
test("a development compile whose pseudo catalog is gone is stale", () => {
	const dirs = compiled();
	const pseudo = join(dirs.app, ".i18n/en-XA.json");
	writeFileSync(join(dirs.app, "src/lib/paraglide/runtime.js"), 'export const locales = ["en", "en-XA"];');
	writeFileSync(pseudo, "{}");
	at(pseudo, 1_000);
	expect(isStale(true, dirs)).toBe(false);
	rmSync(pseudo);
	expect(isStale(true, dirs)).toBe(true);
});

// A delete or a rename leaves no file with a newer time: only the folder that lost or renamed the entry says so.
test.each([
	["a deleted catalog", (m: string) => rmSync(join(m, "panel/en.json"))],
	["a renamed catalog", (m: string) => renameSync(join(m, "panel/en.json"), join(m, "panel/fr.json"))],
	["a deleted area", (m: string) => rmSync(join(m, "crew"), { recursive: true })],
	["a renamed area", (m: string) => renameSync(join(m, "crew"), join(m, "team"))],
])("%s makes the compiled messages stale", (_name, change) => {
	const dirs = compiled();
	change(join(dirs.repo, "i18n/messages"));
	expect(isStale(false, dirs)).toBe(true);
});

test.each(["apps/desktop/bun.lock", "scripts/i18n/generate.ts", "scripts/crew-news.ts"])(
	"a changed %s makes the compiled messages stale",
	(file) => {
		const dirs = compiled();
		const path = join(dirs.repo, file);
		mkdirSync(join(path, ".."), { recursive: true });
		writeFileSync(path, "");
		at(path, 3_000);
		expect(isStale(false, dirs)).toBe(true);
	},
);

test("a deleted generated wrapper of the messages is made again", () => {
	const dirs = compiled();
	rmSync(join(dirs.app, "src/lib/i18n/messages.gen.ts"));
	expect(isStale(false, dirs)).toBe(true);
});
