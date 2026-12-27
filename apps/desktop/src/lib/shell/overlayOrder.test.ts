// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { loadStyles } from "../../../test/motion.ts";

// The layer rule (#1525): what was on screen when a modal opens goes under it. The palette and the capture viewer are
// full-window modals the app draws itself, and the rail and the corner cards painted over both.
const src = (p: string) => new URL(p, import.meta.url).pathname;
let unload;
afterEach(() => (unload?.(), (document.body.innerHTML = "")));

/** The `z-index` the component's compiled stylesheet gives `selector` (happy-dom resolves no cascade). */
async function z(component: string, selector: string) {
	unload?.();
	unload = await loadStyles([src(component)]);
	const rules = [...document.styleSheets].flatMap((s) => [...s.cssRules]);
	const rule = rules.find((r) => r.selectorText?.replace(/\.svelte-\w+/g, "").split(",").some((s) => s.trim() === selector) && r.style.zIndex);
	return Number(rule?.style.zIndex);
}

test("the palette and the capture viewer cover the rail and the corner", async () => {
	const corner = await z("./CornerStack.svelte", ".corner-column");
	const rail = await z("./WorkspaceRail.svelte", ".edge-handle");
	const above = Math.max(corner, rail);
	expect(above).toBeGreaterThan(0);
	expect(await z("../components/Palette.svelte", ".backdrop")).toBeGreaterThan(above);
	expect(await z("../crew/chat/CaptureViewer.svelte", ".viewer")).toBeGreaterThan(above);
});
