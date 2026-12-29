// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { afterEach, beforeEach, expect, jest, test } from "bun:test";
import { Terminal } from "@xterm/xterm";
import { SEED } from "#lib/components/terminal/sink.ts";
import { REST_DELAY_MS, imeStagingKey, keepTextareaAtRest, seenHistory } from "./xtermInput.ts";

// Incident (issue #23, Linux = xterm.js on WebKitGTK + IBus, pt-BR dead keys): typing `´` then `e` replayed
// everything typed earlier plus runs of spaces ("sóáá      é   ç    é  ó"). xterm.js never empties its hidden
// textarea: capitals and spaces stay in it (it only `preventDefault`s the other keys), and the dead key reaches
// it as a keyCode-229 keydown outside a composition, whose `CompositionHelper._handleAnyTextareaChanges`
// diffs the WHOLE textarea against its previous value and emits that as input
// (https://github.com/xtermjs/xterm.js/issues/6078, #6012). These tests drive the real @xterm/xterm with the
// event order WebKitGTK/IBus produces and assert the exact bytes that would reach the PTY. xterm defers its
// textarea reads with `setTimeout(0)`, so time is driven with fake timers instead of sleeping.

interface Rig {
	ta: HTMLTextAreaElement;
	input: ReturnType<typeof keepTextareaAtRest>;
	/** Every `onData` payload, i.e. what `Terminal.svelte` writes to the PTY. */
	sent: string[];
	key(type: string, k: string, keyCode: number, init?: KeyboardEventInit): KeyboardEvent;
	/** A key the keyboard types itself (no IME): keydown, default insert into the textarea, keypress, keyup. */
	type(ch: string): void;
	/** `´` + vowel on WebKitGTK/IBus: both keydowns are keyCode 229 and the IM edits the textarea in place. */
	deadAccent(accented: string): void;
}

const terms: Terminal[] = [];

/**
 * What the browser does to a focused textarea: text replaces the selection (or lands at the caret) and the caret
 * ends after it. Not `setRangeText`: happy-dom fires an `input` event from it, a real browser never does.
 */
function replaceSelection(
	ta: HTMLTextAreaElement,
	text: string,
	from = ta.selectionStart,
	to = ta.selectionEnd,
) {
	ta.value = ta.value.slice(0, from) + text + ta.value.slice(to);
	ta.setSelectionRange(from + text.length, from + text.length);
}

function rig(withFix: boolean, opts: { screenReaderMode?: boolean } = {}): Rig {
	const host = document.createElement("div");
	document.body.append(host);
	const term = new Terminal({ allowProposedApi: true, ...opts });
	terms.push(term);
	term.open(host);
	const sent: string[] = [];
	term.onData((d) => sent.push(d));
	const ta = term.textarea as HTMLTextAreaElement;
	ta.focus();
	let input = { composing: () => false, stop: () => {} };
	if (withFix) {
		input = keepTextareaAtRest(term);
		// What Terminal.svelte's single custom key handler does with it.
		term.attachCustomKeyEventHandler((e) => !imeStagingKey(e, input.composing()));
	}

	const typeInto = (text: string) => replaceSelection(ta, text);
	const key: Rig["key"] = (type, k, keyCode, init = {}) => {
		const ev = new KeyboardEvent(type, { key: k, bubbles: true, cancelable: true, ...init });
		Object.defineProperty(ev, "keyCode", { get: () => keyCode });
		ta.dispatchEvent(ev);
		return ev;
	};
	return {
		ta,
		input,
		sent,
		key,
		type(ch) {
			const keyCode = ch === " " ? 32 : ch.toUpperCase().charCodeAt(0);
			const down = key("keydown", ch, keyCode, { shiftKey: ch !== ch.toLowerCase() });
			// A keydown xterm cancelled sends no keypress and inserts nothing: xterm sends most keys from the keydown.
			if (!down.defaultPrevented) {
				typeInto(ch);
				const press = new KeyboardEvent("keypress", { key: ch, bubbles: true, cancelable: true });
				Object.defineProperty(press, "charCode", { get: () => ch.charCodeAt(0) });
				ta.dispatchEvent(press);
			}
			key("keyup", ch, keyCode);
			jest.advanceTimersByTime(1);
		},
		deadAccent(accented) {
			key("keydown", "Dead", 229);
			typeInto("´"); // staged preedit: no input event, nothing committed yet
			key("keyup", "Dead", 229);
			jest.advanceTimersByTime(1);
			key("keydown", "Process", 229);
			// The IM replaces the staged `´` with the composed character and WebKit reports the commit as an input.
			typeInto(accented);
			ta.dispatchEvent(new InputEvent("input", { data: accented, inputType: "insertText", bubbles: true }));
			key("keyup", "e", 229);
			jest.advanceTimersByTime(1);
		},
	};
}

beforeEach(() => jest.useFakeTimers());
afterEach(() => {
	terms.splice(0).forEach((t) => t.dispose());
	jest.useRealTimers();
});

test("dead acute + e after typed words reaches the PTY as the accent alone, not the textarea residue", () => {
	const r = rig(true);
	for (const c of "Foi so ") r.type(c);
	const before = r.sent.join("");
	r.deadAccent("é");
	// Only the composed accent may follow what was already sent; the dead key itself sends nothing.
	expect(r.sent.join("").slice(before.length)).toBe("é");
});

test("three accents in a row never replay earlier ones (the accumulation in the report)", () => {
	const r = rig(true);
	for (const c of "Ele ") r.type(c);
	const before = r.sent.join("");
	r.deadAccent("é");
	r.type(" ");
	r.deadAccent("á");
	r.type(" ");
	r.deadAccent("ó");
	expect(r.sent.join("").slice(before.length)).toBe("é á ó");
});

test("the hidden textarea holds no residue once a key has been delivered (nothing left to replay)", () => {
	const r = rig(true);
	for (const c of "Hi There ") r.type(c);
	expect(r.ta.value).toBe("");
	expect(r.sent.join("")).toBe("Hi There ");
});

test("without the fix the same sequence replays the textarea (guards the harness: it must reproduce the bug)", () => {
	const r = rig(false);
	for (const c of "Foi so ") r.type(c);
	const before = r.sent.join("");
	r.deadAccent("é");
	expect(r.sent.join("").slice(before.length)).not.toBe("é");
});

test("a composition in flight is never cleared under the IME, and is emptied only after xterm sent it", () => {
	const r = rig(true);
	r.ta.dispatchEvent(new CompositionEvent("compositionstart", { data: "", bubbles: true }));
	r.ta.value = "ni";
	r.ta.dispatchEvent(new CompositionEvent("compositionupdate", { data: "ni", bubbles: true }));
	r.key("keyup", "i", 229);
	jest.advanceTimersByTime(1);
	expect(r.ta.value).toBe("ni");
	r.ta.value = "你";
	r.ta.dispatchEvent(new CompositionEvent("compositionend", { data: "你", bubbles: true }));
	jest.advanceTimersByTime(1);
	expect(r.sent.join("")).toBe("你");
	expect(r.ta.value).toBe("");
});

test("a dead-key + vowel commit through insertText sends the composed character exactly once", () => {
	const r = rig(true);
	r.key("keydown", "Dead", 229);
	r.key("keyup", "Dead", 229);
	r.key("keydown", "e", 229);
	replaceSelection(r.ta, "é", r.ta.selectionStart, r.ta.selectionEnd);
	r.ta.dispatchEvent(new InputEvent("input", { data: "é", inputType: "insertText", bubbles: true }));
	r.key("keyup", "e", 229);
	jest.advanceTimersByTime(1);
	expect(r.sent.join("")).toBe("é");
});

test("only keyCode-229 keydowns outside a composition are IM staging (every other key still reaches xterm)", () => {
	const ev = (type: string, keyCode: number) => ({ type, keyCode });
	expect(imeStagingKey(ev("keydown", 229), false)).toBe(true);
	expect(imeStagingKey(ev("keydown", 229), true)).toBe(false); // xterm's CompositionHelper owns it
	expect(imeStagingKey(ev("keyup", 229), false)).toBe(false);
	expect(imeStagingKey(ev("keydown", 13), false)).toBe(false); // Enter
	expect(imeStagingKey(ev("keydown", 8), false)).toBe(false); // Backspace
});

// Incident (linux idle, #289): a focused xterm.js terminal keeps WebKit's caret animator and display link running
// through its helper textarea (an empty, collapsed caret): ~97 wakeups a second, 1.5 % of a core against 0.55 %
// unfocused. A ranged selection has no caret, so the textarea rests holding one selected placeholder
// (`components/terminal/sink.ts`, the native terminal's input sink). The placeholder must never reach the pty, and
// typing, IME composition, paste and screen readers must behave as before. It is set only after REST_DELAY_MS of
// quiet, never inside a key's or a click's own gesture: WebKitGTK publishes a range selection made there to the
// PRIMARY selection (measured: a sentinel became the placeholder after the first capital letter).
const atRest = (ta: HTMLTextAreaElement) =>
	ta.value === SEED && ta.selectionStart === 0 && ta.selectionEnd === SEED.length;
const quiet = () => jest.advanceTimersByTime(REST_DELAY_MS);

test("a focused, idle terminal's textarea rests on a selected placeholder, never a collapsed caret", () => {
	const r = rig(true);
	expect(atRest(r.ta)).toBe(false);
	jest.advanceTimersByTime(REST_DELAY_MS - 1);
	expect(atRest(r.ta)).toBe(false);
	jest.advanceTimersByTime(1);
	expect(atRest(r.ta)).toBe(true);
});

test("it rests again after a blur and a refocus (xterm empties the textarea on blur)", () => {
	const r = rig(true);
	quiet();
	r.ta.dispatchEvent(new FocusEvent("blur"));
	r.ta.value = ""; // xterm's blur handler
	r.ta.dispatchEvent(new FocusEvent("focus"));
	expect(atRest(r.ta)).toBe(false); // the click that focused it is a gesture
	quiet();
	expect(atRest(r.ta)).toBe(true);
});

test("a focus that finds the textarea holding a mouse selection (xterm's Linux PRIMARY trick) leaves it alone", () => {
	const r = rig(true);
	quiet();
	r.ta.value = "selected text";
	r.ta.select();
	r.ta.dispatchEvent(new FocusEvent("focus"));
	quiet();
	expect([r.ta.value, r.ta.selectionStart, r.ta.selectionEnd]).toEqual(["selected text", 0, 13]);
});

test("a key empties the textarea in its own task and every key restarts the quiet period (no range selection inside a gesture)", () => {
	const r = rig(true);
	quiet();
	expect(atRest(r.ta)).toBe(true);
	for (const c of "Ls la ") {
		r.type(c); // r.type advances 1 ms: the sweep has run
		expect(r.ta.value).toBe("");
		expect(r.ta.selectionStart).toBe(r.ta.selectionEnd); // collapsed: nothing for WebKit to publish to PRIMARY
		jest.advanceTimersByTime(REST_DELAY_MS - 2);
		expect(atRest(r.ta)).toBe(false);
	}
	jest.advanceTimersByTime(2);
	expect(atRest(r.ta)).toBe(true);
});

test("typing never sends the placeholder, however often the textarea rested in between", () => {
	const r = rig(true);
	quiet();
	for (const c of "Ls") r.type(c);
	quiet();
	for (const c of " la ") r.type(c);
	r.key("keydown", "Enter", 13);
	r.key("keyup", "Enter", 13);
	jest.advanceTimersByTime(1);
	expect(r.sent.join("")).toBe("Ls la \r");
	quiet();
	expect(atRest(r.ta)).toBe(true);
});

test("an IME composition over a resting textarea sends exactly the composed text (no placeholder, no lost first char)", () => {
	const r = rig(true);
	quiet();
	r.key("keydown", "Process", 229);
	r.ta.dispatchEvent(new CompositionEvent("compositionstart", { data: "", bubbles: true }));
	// What WebKit does: the preedit replaces whatever the textarea has selected.
	replaceSelection(r.ta, "n", r.ta.selectionStart, r.ta.selectionEnd);
	r.ta.dispatchEvent(new CompositionEvent("compositionupdate", { data: "n", bubbles: true }));
	jest.advanceTimersByTime(1);
	replaceSelection(r.ta, "ni", 0, r.ta.value.length);
	r.ta.dispatchEvent(new CompositionEvent("compositionupdate", { data: "ni", bubbles: true }));
	r.key("keyup", "i", 229);
	quiet(); // a long pause in the middle of a composition
	expect(r.ta.value).toBe("ni"); // never rewritten under the IME
	replaceSelection(r.ta, "你", 0, r.ta.value.length);
	r.ta.dispatchEvent(new CompositionEvent("compositionend", { data: "你", bubbles: true }));
	jest.advanceTimersByTime(1);
	expect(r.sent.join("")).toBe("你");
	expect(r.ta.value).toBe("");
	quiet();
	expect(atRest(r.ta)).toBe(true);
});

test("a second composition after the first sends its own text only", () => {
	const r = rig(true);
	quiet();
	for (const word of ["你", "好"]) {
		r.ta.dispatchEvent(new CompositionEvent("compositionstart", { data: "", bubbles: true }));
		replaceSelection(r.ta, word, r.ta.selectionStart, r.ta.selectionEnd);
		r.ta.dispatchEvent(new CompositionEvent("compositionupdate", { data: word, bubbles: true }));
		jest.advanceTimersByTime(1);
		r.ta.dispatchEvent(new CompositionEvent("compositionend", { data: word, bubbles: true }));
		jest.advanceTimersByTime(1);
	}
	expect(r.sent.join("")).toBe("你好");
});

test("paste sends the clipboard text once and the textarea rests after it", () => {
	const r = rig(true);
	quiet();
	const data = new DataTransfer();
	data.setData("text/plain", "echo hi\nls");
	r.ta.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
	jest.advanceTimersByTime(1);
	expect(r.sent.join("")).toBe("echo hi\rls");
	expect(r.ta.value).toBe("");
	quiet();
	expect(atRest(r.ta)).toBe(true);
});

test("with screen reader mode on, the textarea never rests: the reader announces its text", () => {
	const r = rig(true, { screenReaderMode: true });
	quiet();
	expect(r.ta.value).toBe("");
	r.type("a");
	quiet();
	expect(r.ta.value).toBe("");
});

test("stop() detaches every listener and timer: a later key leaves the textarea alone", () => {
	const r = rig(true);
	r.input.stop();
	r.ta.value = "x";
	r.key("keyup", "x", 88);
	quiet();
	expect(r.ta.value).toBe("x");
	expect(jest.getTimerCount()).toBe(0);
});

// Incident (hostd died and came back, and every start of the app, web terminal): the history was parsed as new output,
// so xterm's answers to questions already answered were typed into the running program (`^[[?1;2c` at the prompt).
test("history a view had before is drawn and not answered; the rest, and a key meanwhile, go to the program", () => {
	const host = document.createElement("div");
	document.body.append(host);
	const term = new Terminal({ allowProposedApi: true });
	terms.push(term);
	term.open(host);
	const history = seenHistory(term);
	const sent: string[] = [];
	term.onData((d) => history.answersAgain(d) || sent.push(d));
	const asks = "\x1b[c\x1b[>c\x1b[5n\x1b[6n\x1b[?6n\x1b[?25$p\x1b[4$p\x1bP$qm\x1b\\\x1b[?1004h";
	const seen = `${asks}before`;
	// A key pressed while the history is being read: xterm sends it from inside the same stretch of time.
	const key = term.parser.registerOscHandler(777, () => (term.input("\x1b[A"), true));
	const bytes = new TextEncoder().encode(`${seen}\x1b]777;\x07\x1b[c`);
	let done = 0;
	history.write(bytes, bytes.length - "\x1b[c".length, () => done++);
	jest.runAllTimers();
	key.dispose();
	expect(done).toBe(1);
	expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe("before");
	expect(sent).toEqual(["\x1b[A", "\x1b[?1;2c"]);
	term.write("\x1b[5n");
	jest.runAllTimers();
	expect(sent.at(-1)).toBe("\x1b[0n");
});
