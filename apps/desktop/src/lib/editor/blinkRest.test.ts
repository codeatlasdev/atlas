// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, jest, test } from "bun:test";

// Incident (linux idle, #289): a focused CodeMirror editor with nothing happening cost 22 % of a core and ~800
// wakeups a second in the release app on WebKitGTK (blurred: 0.5 %, 19 wakeups). The cause is CodeMirror's own
// caret blink: a CSS animation on `.cm-cursorLayer` that WebKitGTK ticks at the display rate for as long as the
// editor has focus (`animation: none` on it: 2.2 %, 126 wakeups). So the caret blinks for 10 s after the last key,
// click or focus and then stays solid, as GTK's own `gtk-cursor-blink-timeout` does and as the native terminal's
// cursor does (`term/blink.rs`). Layout and animation are not computed in happy-dom: the stylesheet is pinned
// (like caret.test.ts) and the timer is driven with fake timers.
const { EditorView } = await import("codemirror");
const { EditorState } = await import("@codemirror/state");
const { atlasTheme } = await import("#lib/cm.ts");
const { editorExtensions } = await import("./setup.ts");
const { EDITOR_PREF_DEFAULTS } = await import("./settings.ts");
const { blinkRest, BLINK_REST_CLASS, BLINK_REST_MS } = await import("./blinkRest.ts");

let views = [];
function mount(extensions = [atlasTheme, blinkRest()]) {
	const parent = document.createElement("div");
	document.body.append(parent);
	const view = new EditorView({ parent, state: EditorState.create({ doc: "hello\nworld", extensions }) });
	views.push([view, parent]);
	return view;
}
const resting = (v) => v.dom.classList.contains(BLINK_REST_CLASS);

beforeEach(() => jest.useFakeTimers());
afterEach(() => {
	for (const [v, p] of views.splice(0)) {
		v.destroy();
		p.remove();
	}
	jest.useRealTimers();
});

test("the caret blinks while the editor is in use and rests once it has been idle for the grace period", () => {
	const v = mount();
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(BLINK_REST_MS - 1);
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(1);
	expect(resting(v)).toBe(true);
});

test("typing, moving the caret and focusing each wake the blink and restart the grace period", () => {
	const v = mount();
	jest.advanceTimersByTime(BLINK_REST_MS);
	expect(resting(v)).toBe(true);

	v.dispatch({ changes: { from: 0, insert: "x" } });
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(BLINK_REST_MS - 1);
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(1);
	expect(resting(v)).toBe(true);

	v.dispatch({ selection: { anchor: 3 } });
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(BLINK_REST_MS);
	expect(resting(v)).toBe(true);

	jest.advanceTimersByTime(BLINK_REST_MS);
	expect(resting(v)).toBe(true);
	v.focus();
	jest.advanceTimersByTime(100); // CodeMirror reports a focus change from its observer, not synchronously
	expect(v.hasFocus).toBe(true);
	expect(resting(v)).toBe(false);
});

test("a key held down keeps pushing the rest back: the editor never rests while it is being typed in", () => {
	const v = mount();
	for (let i = 0; i < 5; i++) {
		jest.advanceTimersByTime(BLINK_REST_MS - 1);
		v.dispatch({ changes: { from: 0, insert: "a" } });
	}
	expect(resting(v)).toBe(false);
});

test("a destroyed editor leaves no timer behind", () => {
	const v = mount();
	const dom = v.dom;
	v.destroy();
	views = views.filter(([x]) => x !== v);
	jest.advanceTimersByTime(BLINK_REST_MS * 2);
	expect(dom.classList.contains(BLINK_REST_CLASS)).toBe(false); // a live timer would have added it
});

test("the resting class stops the cursor layer's animation, and the blink it replaces is CodeMirror's own", () => {
	mount();
	const sheet = [...document.querySelectorAll("style")].map((s) => s.textContent ?? "").join("\n");
	// The theme rule: under the class, the cursor layer has no animation (!important: CodeMirror's base theme sets it
	// on `.cm-focused > .cm-scroller > .cm-cursorLayer`, which is more specific).
	const rest = [...sheet.matchAll(/([^{}]+)\{([^}]*)\}/g)].find(
		(m) => m[1].includes(BLINK_REST_CLASS) && m[1].includes(".cm-cursorLayer"),
	);
	expect(rest?.[2]).toMatch(/animation:\s*none\s*!important/);
	expect(sheet).toMatch(/animation:[^;}]*cm-blink/);
});

test("the app's real editor setup includes it: an idle editor built the way Editor.svelte builds it rests", () => {
	const features = {
		bracketColors: false,
		indentGuides: false,
		stickyScroll: false,
		foldGutter: false,
		selectionMatches: false,
		minimap: false,
		wrap: false,
	};
	const { base } = editorExtensions({ prefs: EDITOR_PREF_DEFAULTS, features });
	const v = mount([atlasTheme, base]);
	expect(resting(v)).toBe(false);
	jest.advanceTimersByTime(BLINK_REST_MS);
	expect(resting(v)).toBe(true);
});
