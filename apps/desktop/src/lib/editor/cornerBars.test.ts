// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The corner card ("Enable omp integration") sat over the editor's status bar (Spaces, encoding, language) and over the
// PDF viewer's bottom toolbar. Both sit at the window's bottom right, where the column must lift itself above them.
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { CORNER_GAP, CORNER_ID } from "#lib/shell/cornerStack.ts";

await (await import("../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { default: StatusBar } = await import("./StatusBar.svelte");
const { default: PdfToolbar } = await import("#lib/viewers/pdf/PdfToolbar.svelte");

const realRO = globalThis.ResizeObserver;
// `HTMLElement` has no `getBoundingClientRect` of its own (it is `Element`'s): assigning the old one back would leave a
// copy here that hides every later file's stub of `Element.prototype`.
const realRect = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "getBoundingClientRect");
let column;
let done;
beforeEach(() => {
	globalThis.ResizeObserver = class {
		observe() {}
		disconnect() {}
	};
	Object.defineProperty(window, "innerWidth", { value: 1200, configurable: true });
	Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
	// The pane's bottom bar: the last 30 px of the window, on its right half.
	HTMLElement.prototype.getBoundingClientRect = () => new DOMRect(700, 770, 500, 30);
	column = Object.assign(document.createElement("div"), { id: CORNER_ID });
	document.body.append(column);
});
afterEach(() => {
	done?.();
	document.body.innerHTML = "";
});
afterAll(() => {
	globalThis.ResizeObserver = realRO;
	if (realRect) Object.defineProperty(HTMLElement.prototype, "getBoundingClientRect", realRect);
	else delete HTMLElement.prototype.getBoundingClientRect;
});

const lift = () => column.style.getPropertyValue("--corner-lift");
function show(Component, props) {
	const target = document.body.appendChild(document.createElement("div"));
	const app = flushSync(() => mount(Component, { target, props }));
	done = () => (unmount(app), target.remove(), (done = undefined));
}
const bars = [
	[
		"the editor's status bar",
		StatusBar,
		{
			input: {
				line: 1,
				col: 1,
				selections: { count: 1, chars: 0, lines: 1 },
				indent: { style: "space", size: 2, detected: true },
				eol: "lf",
				encoding: "utf-8",
				language: { id: "typescript", label: "TypeScript" },
				problems: { errors: 0, warnings: 0 },
				tier: "normal",
				wrap: false,
			},
			onaction() {},
		},
	],
	["the PDF toolbar", PdfToolbar, { search: { open: false }, page: 1, total: 3, pct: 100, zoom: "width" }],
];

test.each(bars)("the corner column lifts above %s, and drops when it goes", (_name, Component, props) => {
	show(Component, props);
	expect(lift()).toBe(`${30 + CORNER_GAP}px`);
	done();
	expect(lift()).toBe("0px");
});

test.each(bars)("%s in a tab that is not on screen lifts nothing", (_name, Component, props) => {
	show(Component, { ...props, shown: false });
	expect(["", "0px"]).toContain(lift());
});
