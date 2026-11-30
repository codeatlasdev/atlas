// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import fixture from "../__fixtures__/maximize-rect.json";
import { until } from "../../../test/until.ts";
import { maxButtonState, watchMaximizeRect } from "./maximizeRect.ts";

// Windows 11 shows the snap-layout flyout over a maximize button only when the window answers the hit test over it
// (docs/desktop.md, "Windows: the title bar and snap layouts"). The title bar is the page's, so Rust learns where the
// button is from the page: these tests pin when the page says so, and what it says.

/** A fake native side: every `invoke` the watcher makes, in order. */
type Report = { cmd: string; args: { rect: unknown } };
let sent: Report[];
let fullscreen: boolean;
let dpr: number;
let box: { x: number; y: number; width: number; height: number };
let button: HTMLElement;
let stop: (() => void) | undefined;

const invoke = async (cmd: string, args: Report["args"]) => {
	sent.push({ cmd, args });
};
const rects = () => sent.map((s) => s.args.rect);

beforeEach(() => {
	sent = [];
	fullscreen = false;
	dpr = 1.25;
	// The button of WindowControls.svelte: the middle of three 46 px buttons that end at the right edge of a 1280 px
	// viewport and start at its top; happy-dom has no layout, so the box is what a browser would measure.
	box = { x: 1188, y: 0, width: 46, height: 48 };
	button = document.createElement("button");
	button.getBoundingClientRect = () => ({
		...box,
		left: box.x,
		top: box.y,
		right: box.x + box.width,
		bottom: box.y + box.height,
	});
	document.body.append(button);
	document.documentElement.removeAttribute("dir");
	document.documentElement.lang = "en";
	Object.defineProperty(window, "devicePixelRatio", { get: () => dpr, configurable: true });
});
afterEach(() => {
	stop?.();
	stop = undefined;
	document.body.innerHTML = "";
});

const watch = () =>
	(stop = watchMaximizeRect({ button: () => button, invoke, fullscreen: async () => fullscreen }));

test("it reports the button as the page measures it, with the device pixel ratio, as soon as it starts", async () => {
	watch();
	await until(() => sent.length > 0, "the first report");
	expect(sent).toEqual([{ cmd: "snap_max_rect", args: fixture }]);
});

test("the report is what Rust's contract fixture holds, field for field", async () => {
	watch();
	await until(() => sent.length > 0, "the first report");
	// `crates/atlas-desktop/src/snap_hit.rs` deserializes this very file into `MaxButton`.
	expect(Object.keys(sent[0].args.rect).sort()).toEqual(["dpr", "h", "w", "x", "y"]);
	expect(sent[0].args.rect).toEqual({ x: 1188, y: 0, w: 46, h: 48, dpr: 1.25 });
});

test("a window resize moves the rectangle: it is reported again", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	box = { x: 888, y: 0, width: 46, height: 48 };
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 2, "the report after the resize");
	expect(rects()[1]).toEqual({ x: 888, y: 0, w: 46, h: 48, dpr: 1.25 });
});

test("page zoom changes the ratio and the layout: the new pair is reported", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	// Ctrl+= to 150 % on a 125 % display: the ratio the page reports is 1.875 and the CSS box moved with the viewport.
	dpr = 1.875;
	box = { x: 836, y: 0, width: 46, height: 48 };
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 2, "the report after the zoom");
	expect(rects()[1]).toEqual({ x: 836, y: 0, w: 46, h: 48, dpr: 1.875 });
});

test("a change of language is reported, a right-to-left layout included", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	// Right to left puts the caption buttons on the other side of the row: the rectangle is wherever the page now has it.
	box = { x: 46, y: 0, width: 46, height: 48 };
	document.documentElement.dir = "rtl";
	document.documentElement.lang = "ar";
	await until(() => sent.length === 2, "the report after the language switch");
	expect(rects()[1]).toEqual({ x: 46, y: 0, w: 46, h: 48, dpr: 1.25 });
});

test("a change that leaves the rectangle where it was says nothing", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	window.dispatchEvent(new Event("resize"));
	document.documentElement.lang = "pt-BR";
	// The next real change is the barrier: had the no-op reported, it would be report 2, not this one.
	box = { x: 700, y: 0, width: 46, height: 48 };
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length >= 2, "the report after the real change");
	expect(rects()).toEqual([fixture.rect, { x: 700, y: 0, w: 46, h: 48, dpr: 1.25 }]);
});

test("in full screen there is no maximize button: Rust is told to take the rectangle away, and gets it back on leaving", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	fullscreen = true;
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 2, "the report in full screen");
	expect(rects()[1]).toBeNull();
	fullscreen = false;
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 3, "the report after leaving full screen");
	expect(rects()[2]).toEqual(rects()[0]);
});

test("a button that is not on screen (no box, or not rendered) is reported as none", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	box = { x: 0, y: 0, width: 0, height: 0 };
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 2, "the report of an empty box");
	expect(rects()[1]).toBeNull();
	button.remove();
	const gone = watchMaximizeRect({ button: () => null, invoke, fullscreen: async () => false });
	await until(() => sent.length === 3, "the report of no button");
	expect(rects()[2]).toBeNull();
	gone();
});

test("a failed report is retried by the next change, not forgotten", async () => {
	let fail = true;
	const flaky = async (cmd: string, args: Report["args"]) => {
		sent.push({ cmd, args });
		if (fail) throw new Error("the window is not ready");
	};
	stop = watchMaximizeRect({ button: () => button, invoke: flaky, fullscreen: async () => false });
	await until(() => sent.length === 1, "the first, failed report");
	fail = false;
	window.dispatchEvent(new Event("resize"));
	await until(() => sent.length === 2, "the retry");
	expect(rects()[1]).toEqual(rects()[0]);
});

test("stopping takes the rectangle away and ends the reports", async () => {
	watch();
	await until(() => sent.length === 1, "the first report");
	stop();
	stop = undefined;
	await until(() => sent.length === 2, "the report on stopping");
	expect(rects()[1]).toBeNull();
	box = { x: 100, y: 0, width: 46, height: 48 };
	window.dispatchEvent(new Event("resize"));
	// A second watcher is the barrier: its first report lands after anything the stopped one would have sent.
	const other: Report[] = [];
	const barrier = watchMaximizeRect({
		button: () => button,
		invoke: async (cmd, args) => void other.push({ cmd, args }),
		fullscreen: async () => false,
	});
	await until(() => other.length > 0, "the barrier's report");
	barrier();
	expect(sent.length).toBe(2);
});

test("hover and press come back from Rust, because the page under the native window sees no mouse", () => {
	expect(maxButtonState("none", "enter")).toBe("hover");
	expect(maxButtonState("hover", "down")).toBe("press");
	// The release maximizes or restores; the pointer is still on the button.
	expect(maxButtonState("press", "up")).toBe("hover");
	expect(maxButtonState("press", "leave")).toBe("none");
	expect(maxButtonState("hover", "leave")).toBe("none");
	// Anything Rust might add later is not a state.
	expect(maxButtonState("hover", "unknown")).toBe("hover");
});
