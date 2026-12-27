// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { loadStyles } from "../../../test/motion.ts";

// The layer rule (#1525): what was on screen when a modal opens goes under it. The covers the app draws itself (palette,
// capture viewer, a chat picture enlarged, crew setup) are full-window modals, and the corner cards painted over some.
const src = (p: string) => new URL(p, import.meta.url).pathname;
let unload;
afterEach(() => (unload?.(), (document.body.innerHTML = "")));

/** The `z-index` of `selector` in the component's compiled stylesheet, `var()` resolved by app.css. */
async function z(component: string, selector: string) {
	unload?.();
	unload = await loadStyles([src(component)], [src("../../app.css")]);
	const rules = [...document.styleSheets].flatMap((s) => [...s.cssRules]);
	const rule = rules.find(
		(r) =>
			r.style?.zIndex &&
			r.selectorText
				.replace(/\.svelte-\w+/g, "")
				.split(",")
				.some((s) => s.trim() === selector),
	);
	let value = String(rule?.style.zIndex);
	const name = /var\((--[\w-]+)\)/.exec(value)?.[1];
	if (name)
		value = value.replace(/var\([^)]*\)/, rules.map((r) => r.style?.getPropertyValue(name)).find(Boolean));
	// `calc(x + 1)` is the only arithmetic used.
	return value
		.replace(/^calc\((.*)\)$/, "$1")
		.split("+")
		.reduce((sum, n) => sum + Number(n), 0);
}

test.each([
	["../components/Palette.svelte", ".backdrop"],
	["../crew/chat/CaptureViewer.svelte", ".viewer"],
	["../crew/chat/TaskImages.svelte", ".lightbox"],
	["../crew/onboarding/CrewOnboarding.svelte", ".overlay"],
])("%s covers the corner", async (component, selector) => {
	const corner = await z("./CornerStack.svelte", ".corner-column");
	expect(corner).toBeGreaterThan(0);
	// The workspace rail (1700) sits between the corner and a cover.
	expect(await z(component, selector)).toBeGreaterThan(Math.max(corner, 1700));
});
