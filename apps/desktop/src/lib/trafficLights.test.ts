// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { ZOOM_LEVELS } from "./zoom.ts";

// The macOS traffic lights live in the window's title band, which the page draws around: `.content` starts
// `--window-pad` below the window top and its first row (project header, empty states) is `--title-row` tall; the
// sidebar's first row (`.drag`) spans the same band. The lights must be centred on that band by construction.
//
// tao (`inset_traffic_lights`) resizes the title-bar container to `button + y` and leaves each 14 px button at its
// stock frame origin 9 px above the container's bottom, so the button's top edge sits at window y = `y - 9`
// (stock: container 32 px, top at 9; measured on macOS 27 with an NSWindow, buttons are 14x14 at origin.y 9).
// The lights' centre is therefore `y - 9 + 14 / 2 = y - 2`.
const BUTTON = 14;
const STOCK_BUTTON_ORIGIN_Y = 9;

const css = readFileSync(new URL("../app.css", import.meta.url), "utf8");
const conf = JSON.parse(
	readFileSync(new URL("../../../../crates/atlas-desktop/tauri.conf.json", import.meta.url), "utf8"),
);
const read = (name: string, src = css) => {
	const m = src.match(new RegExp(`${name}:\\s*(\\d+)px`));
	if (!m) throw new Error(`${name} missing`);
	return Number(m[1]);
};
const read1 = (file: string) => readFileSync(new URL(file, import.meta.url), "utf8");

/** A `:root` length of app.css in CSS px at layout zoom `zoom` (`--app-zoom`): px, `calc`, `min`, `max`. */
function lengthAt(name: string, zoom: number): number {
	const value = css.match(new RegExp(`^\\t${name}:\\s*(.+);$`, "m"))?.[1];
	if (!value) throw new Error(`${name} missing`);
	const js = value
		.replaceAll("var(--app-zoom)", String(zoom))
		.replace(/calc/g, "")
		.replace(/(min|max)\(/g, "Math.$1(")
		.replace(/px/g, "");
	return Function(`return ${js}`)() as number;
}

/** What the content's top margin, and so its first row, starts at. */
const TOP = css.match(/\n\.content \{[^}]*?margin: var\((--[\w-]+)\)/)![1];
const lightsY = conf.app.windows[0].trafficLightPosition.y;

// The lights are native and stay at one window point; the page scales with ⌘+ ⌘−, so the band has to make up for it.
test("traffic lights are centred on the title row at every zoom step the app offers", () => {
	const lightsCentre = lightsY - STOCK_BUTTON_ORIGIN_Y + BUTTON / 2;
	const centres = ZOOM_LEVELS.map(
		(z) => Math.round((lengthAt(TOP, z) + lengthAt("--title-row", z) / 2) * z * 100) / 100,
	);
	expect(centres).toEqual(ZOOM_LEVELS.map(() => lightsCentre));
	// The row never grows past its natural height, and keeps room for its 24 px buttons up to 200 %.
	for (const z of ZOOM_LEVELS) expect(lengthAt("--title-row", z)).toBeLessThanOrEqual(40);
	for (const z of ZOOM_LEVELS.filter((z) => z <= 2))
		expect(lengthAt("--title-row", z)).toBeGreaterThanOrEqual(28);
});

test("the room kept for the lights covers them at every zoom step", () => {
	for (const z of ZOOM_LEVELS) expect(lengthAt("--lights-inset", z) * z).toBeGreaterThanOrEqual(70);
});

test("every first row is built from the shared title band, not its own number", () => {
	// Sidebar top row: same band as the header, so the toggle/refresh buttons share the lights' centre.
	const sidebar = read1("./components/Sidebar.svelte");
	const drag = sidebar.slice(
		sidebar.indexOf("\t.drag {"),
		sidebar.indexOf("}", sidebar.indexOf("\t.drag {")),
	);
	expect(drag).toContain("height: calc(var(--title-pad) + var(--title-row))");
	expect(drag).toContain("padding-top: var(--title-pad)");
	// Crew workspace sidebar: its first row (`.band`, search and add) is the same band, so the lights have nothing under
	// them; the views are in the row below. The Board's header (`ViewHeader`, nothing left of centre but a title) is the
	// same band too, over the window's left end where the lights sit once the list is hidden.
	for (const [file, selector] of [
		["./crew/workspace/SidebarHeader.svelte", "\t.band {"],
		["./crew/ViewHeader.svelte", "\t.view-head {"],
	]) {
		const src = read1(file);
		const start = src.indexOf(selector);
		expect(start).toBeGreaterThan(-1);
		const rule = src.slice(start, src.indexOf("}", start));
		expect(rule).toContain("height: calc(var(--title-pad) + var(--title-row))");
		expect(rule).toContain("padding: var(--title-pad)");
	}
	// Project header and the empty-state drag strips: the title row itself.
	for (const f of [
		"../routes/(app)/ProjectHeader.svelte",
		"../routes/(app)/NoProject.svelte",
		"../routes/(app)/MissingProject.svelte",
	]) {
		expect(read1(f)).toContain("height: var(--title-row)");
	}
	// `.content` is inset by the window pad; the peek panel starts below the band.
	const content = css.slice(css.indexOf("\n.content {"), css.indexOf("}", css.indexOf("\n.content {")));
	expect(content).toContain("margin: var(--title-pad) var(--window-pad) var(--window-pad) 0");
	expect(css).toContain("top: calc(var(--title-pad) + var(--title-row))");
});
