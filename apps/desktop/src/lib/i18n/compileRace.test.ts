// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isStale } from "../../../scripts/paraglide.ts";

// Regression (#1088): `isStale` runs before the compile lock is taken, so it reads `.i18n` and `i18n/messages` while the
// lock owner's `generateMessages` rewrites and removes files there. `newest()` listed an entry the generator then removed
// and `statSync` threw ENOENT: a parallel `bun test` or `desktop:check` died with it on a catalog edit.
// One run per directory the freshness check lists: `.i18n` (the generated catalogs) and `i18n/messages` (the sources).
test.each([".i18n", "i18n/messages"])(
	"isStale survives files that vanish from %s between listing and stat",
	async (churned) => {
		const repo = mkdtempSync(join(tmpdir(), "atlas-i18n-race-"));
		const app = join(repo, "apps/desktop");
		const out = join(app, "src/lib/paraglide");
		const gen = join(app, ".i18n");
		const messages = join(repo, "i18n/messages/panel");
		for (const d of [out, gen, messages, join(app, "project.inlang")]) mkdirSync(d, { recursive: true });
		writeFileSync(join(out, "messages.js"), "");
		writeFileSync(join(out, "runtime.js"), "");

		// The "other process": what generateMessages does to `.i18n` and the catalogs, in a loop, without pause.
		const churn = join(repo, "churn.ts");
		writeFileSync(
			churn,
			`import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const dirs = [${JSON.stringify(join(churned === ".i18n" ? app : repo, churned === ".i18n" ? ".i18n" : "i18n/messages/panel"))}];
const stop = Date.now() + 8000;
while (Date.now() < stop) {
  for (const d of dirs) {
    mkdirSync(d, { recursive: true });
    for (let i = 0; i < 100; i++) writeFileSync(join(d, i + ".json"), "{}");
    for (let i = 0; i < 100; i++) rmSync(join(d, i + ".json"), { force: true });
  }
}`,
		);
		const proc = Bun.spawn(["bun", churn], { stdout: "ignore", stderr: "pipe" });
		await Bun.sleep(200);
		try {
			const until = Date.now() + 3000;
			while (Date.now() < until) isStale(false, { app, repo });
		} finally {
			proc.kill();
			await proc.exited;
		}
		// Without a throw, the answer is still a boolean about the real state.
		expect(typeof isStale(false, { app, repo })).toBe("boolean");
	},
);
