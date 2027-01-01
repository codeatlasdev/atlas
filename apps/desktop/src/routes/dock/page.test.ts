// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const read = (rel) => readFileSync(join(import.meta.dir, rel), "utf8");
const pages = readdirSync(import.meta.dir)
	.filter((f) => f.endsWith(".svelte"))
	.map(read);
const own = [
	...pages,
	read("../../lib/components/settings/DockSettings.svelte"),
	read("../../lib/stores/dockFeed.svelte.ts"),
	read("../../lib/dockChat.svelte.ts"),
];
const rustMain = read("../../../../../crates/atlas-desktop/src/main.rs");
const rustDock = read("../../../../../crates/atlas-desktop/src/dock.rs");

// A command the page calls but `main.rs` never registers fails only at runtime, in a window nobody has open.
test("every dock command the frontend calls is registered in main.rs", () => {
	const called = new Set(
		own.flatMap((src) => [...src.matchAll(/invoke(?:<[^>]*>)?\(\s*"(dock_[a-z_]+)"/g)].map((m) => m[1])),
	);
	expect(called.size).toBeGreaterThan(8);
	for (const name of called) expect(rustMain, `${name} is not registered`).toContain(`dock::${name},`);
});

test("every dock event the page listens to is one Rust emits", () => {
	const listened = pages.flatMap((p) => [...p.matchAll(/"(dock:\/\/[a-z]+)"/g)].map((m) => m[1]));
	expect(listened.length).toBeGreaterThan(4);
	for (const e of listened) expect(rustDock, e).toContain(`"${e}"`);
});

// A second webview with no workspace: importing a store that needs one builds an empty one that races the real one.
test("the dock's page imports no workspace store", () => {
	for (const src of [...pages, own.at(-1)])
		expect(src).not.toMatch(/stores\/(workspace|projects|agents|crew)\.svelte/);
});
