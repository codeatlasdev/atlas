/**
 * The caret blinks while the editor is in use and rests, solid, after 10 s without a key, click or focus.
 *
 * CodeMirror blinks its drawn caret with a CSS animation on `.cm-cursorLayer`, and WebKitGTK ticks it at the display
 * rate for as long as the editor has focus: a focused, idle editor measured 22 % of a core and ~800 wakeups a second
 * (blurred: 0.5 %, 19), 2.2 % and 126 with the animation off (docs/perf/terminal-linux-idle.md). Resting after a grace
 * period is GTK's own rule (`gtk-cursor-blink-timeout`, 10 s) and the native terminal's (`term/blink.rs`); any
 * transaction that edits or moves the caret, and focus, wake it again.
 */
import { type Extension } from "@codemirror/state";
import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";

export const BLINK_REST_MS = 10_000;
export const BLINK_REST_CLASS = "cm-blink-rest";

const plugin = ViewPlugin.fromClass(
	class {
		timer: ReturnType<typeof setTimeout> | undefined;
		constructor(readonly view: EditorView) {
			this.wake();
		}
		update(u: ViewUpdate) {
			if (u.docChanged || u.selectionSet || u.focusChanged) this.wake();
		}
		wake() {
			clearTimeout(this.timer);
			this.view.dom.classList.remove(BLINK_REST_CLASS);
			this.timer = setTimeout(() => this.view.dom.classList.add(BLINK_REST_CLASS), BLINK_REST_MS);
		}
		destroy() {
			clearTimeout(this.timer);
		}
	},
);

const theme = EditorView.theme({
	// !important: CodeMirror's base theme sets the animation on `.cm-focused > .cm-scroller > .cm-cursorLayer`.
	[`&.${BLINK_REST_CLASS} .cm-cursorLayer`]: { animation: "none !important" },
});

export function blinkRest(): Extension {
	return [plugin, theme];
}
