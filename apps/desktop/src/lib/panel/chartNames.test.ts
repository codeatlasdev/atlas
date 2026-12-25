// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";

// happy-dom has no 2D canvas. Nothing here reads pixels, so every drawing call does nothing.
const pen: unknown = new Proxy(function () {}, {
	get: (_, key) => (key === Symbol.toPrimitive ? () => 0 : pen),
	apply: () => pen,
	set: () => true,
});
const getContext = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = () => pen as CanvasRenderingContext2D;

// The kit draws a chart on a canvas, so its accessible name is all a screen reader gets for it: without one every metric
// reads as the same unnamed chart. Real kit charts.
// Imported after `setup.ts`, not statically: it registers the loader that compiles the `.svelte` files.
const { flushSync, mount, unmount } = await import("svelte");
const { until } = await import("../../../test/until.ts");
const { m } = await import("#lib/i18n/m.ts");
const { default: Charts } = await import("./Charts.svelte");

const target = document.body.appendChild(document.createElement("div"));
const app = mount(Charts, { target, props: { projectId: "p", names: ["api"] } });
afterAll(() => {
	unmount(app);
	target.remove();
	HTMLCanvasElement.prototype.getContext = getContext;
});

const named = (name: string) => target.querySelector(`[role=img][aria-label="${name}"]`);

test("each metric's chart is announced by the metric it shows", async () => {
	const tabs = [...target.querySelectorAll<HTMLButtonElement>("[role=tab]")];
	expect(tabs.map((t) => t.textContent.trim())).toEqual([
		m.panel_kpis_memory(),
		m.panel_kpis_cpu(),
		m.panel_kpis_errors(),
	]);
	for (const tab of tabs) {
		tab.click();
		flushSync();
		const name = tab.textContent.trim();
		await until(() => named(name), `the chart is named "${name}"`);
	}
});
