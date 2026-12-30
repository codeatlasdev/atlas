// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { join } from "node:path";
import { changedScenes } from "./changed.ts";

const app = join(import.meta.dir, "..");
const repo = join(app, "../..");
const run = (...files: string[]) => changedScenes(app, repo, ["changes", "settings-computers"], files);

test("a changed component picks the scenes that import it, however deep", () => {
	expect(run("apps/desktop/src/lib/components/diff/DiffTable.svelte")).toEqual(["changes"]);
	expect(run("crates/atlas-core/src/git_review.rs")).toEqual([]);
});

test("words, app styles and the runner itself touch every scene; another scene's file does not", () => {
	for (const f of [
		"i18n/messages/base/pt-BR.json",
		"apps/desktop/src/app.css",
		"apps/desktop/gallery/run.ts",
	])
		expect(run(f)).toEqual(["changes", "settings-computers"]);
	expect(run("apps/desktop/gallery/scenes/settings-computers.ts")).toEqual(["settings-computers"]);
});
