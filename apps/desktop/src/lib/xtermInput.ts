import type { Terminal } from "@xterm/xterm";
import { SEED, restSink } from "#lib/components/terminal/sink.ts";

/**
 * xterm.js treats its hidden textarea's value as "input still to be sent" but never empties it: capitals and
 * spaces (which it lets the browser insert) pile up there until Enter or blur. A keyCode-229 keydown outside a
 * composition (what WebKitGTK + IBus/IME send for dead keys: `´` then `e` on a pt-BR layout) makes
 * `CompositionHelper._handleAnyTextareaChanges` diff the whole textarea and emit it, so every accent replays
 * what was typed before plus runs of spaces (issue #23; upstream xtermjs/xterm.js#6078, #6012).
 *
 * Two guards, both needed:
 * - `imeStagingKey`: a 229 keydown outside a composition is the IM staging text (a dead key, the vowel after
 *   it); the text itself arrives through `input`/composition events, so xterm must not also diff the textarea.
 *   The terminal's one custom key handler returns `false` for it.
 * - `keepTextareaAtRest`: empties the textarea once a key or composition is settled, leaving nothing to replay.
 *   It runs in a timer queued after xterm's own `setTimeout(0)` reads (keydown/compositionend queue theirs
 *   first; timers at equal delay run in order), and never while a composition is open, which would cancel the
 *   IME's preedit.
 *
 * "At rest" is not empty. A focused textarea with a collapsed caret keeps WebKit's caret animator and display link
 * running even at no size: ~97 wakeups a second and 1.5 % of a core with the terminal idle (0.55 % unfocused;
 * docs/perf/terminal-linux-idle.md). A range selection has no caret, so after `REST_DELAY_MS` of quiet the textarea
 * holds one selected placeholder (`components/terminal/sink.ts`, the native terminal's input sink), which typing or
 * an IME replaces. The delay is not cosmetic: WebKitGTK publishes a range selection made inside a user gesture (a
 * key's or a click's own task, and the timers it queues for about a second) to the PRIMARY selection, which would
 * put the placeholder where the user's middle-click paste reads (measured on the private sway: a sentinel in PRIMARY
 * became the placeholder after the first capital letter). Set later, it is not published. A composition starts from
 * an empty field, so the placeholder goes first. Screen reader mode never rests: the textarea stays empty, as xterm
 * keeps it, and the reader announces its text.
 */

/** What xterm says by itself: device attributes, status, modes, sizes, focus, colors and settings. Never a key. */
const ANSWER = /^\x1b(?:\[[?>]?[\d;]*(?:\$y|[cnRt])|\[[IO]$|\]\d+;(?:\d+;)?rgb:|P[01]\$r)/;

/**
 * Writes history a view was given before without answering it again: what its program asked was answered then, and an
 * answer now is typed into whatever runs. `answersAgain(d)` is true for such an answer; a key pressed while the history
 * is read is not one.
 */
export function seenHistory(term: Terminal) {
	let reading = false;
	return {
		write(bytes: Uint8Array, seen: number, done: () => void) {
			if (!seen) return term.write(bytes, done);
			// xterm parses later and in order: the edges travel with the bytes.
			term.write("", () => (reading = true));
			term.write(bytes.subarray(0, seen), () => (reading = false));
			term.write(bytes.subarray(seen), done);
		},
		answersAgain: (data: string) => reading && ANSWER.test(data),
	};
}

/** Longer than the second WebKit lets a timer inherit the user gesture that queued it. */
export const REST_DELAY_MS = 1500;

/** A keyCode-229 keydown outside a composition is the IM's staging text, not a key (the first guard above). */
export function imeStagingKey(e: Pick<KeyboardEvent, "type" | "keyCode">, composing: boolean): boolean {
	return e.type === "keydown" && e.keyCode === 229 && !composing;
}

/** Keeps the textarea empty after each key and at rest once quiet; `composing()` is true between `compositionstart` and `compositionend`. */
export function keepTextareaAtRest(term: Terminal): { composing: () => boolean; stop: () => void } {
	const ta = term.textarea;
	const host = term.element;
	if (!ta || !host) return { composing: () => false, stop: () => {} };
	let composing = false;
	let sweepTimer: ReturnType<typeof setTimeout> | undefined;
	let restTimer: ReturnType<typeof setTimeout> | undefined;
	/** The placeholder, once nothing has touched the field for `REST_DELAY_MS`: never inside a gesture (see above). */
	const armRest = () => {
		clearTimeout(restTimer);
		if (term.options.screenReaderMode) return;
		restTimer = setTimeout(() => {
			if (!composing && !ta.value && document.activeElement === ta) restSink(ta);
		}, REST_DELAY_MS);
	};
	const sweep = () => {
		clearTimeout(sweepTimer);
		sweepTimer = setTimeout(() => {
			if (composing) return;
			ta.value = "";
			armRest();
		}, 0);
	};
	const on = (target: HTMLElement, type: string, fn: () => void, capture = false) => {
		target.addEventListener(type, fn, capture);
		return () => target.removeEventListener(type, fn, capture);
	};
	const offs = [
		// xterm's CompositionHelper reads the field's length at `compositionstart` as where the composition begins, and
		// the preedit replaces the selected placeholder: empty it first. Captured on an ancestor, so it runs before
		// xterm's own listener on the textarea whatever the order they were added in.
		on(
			host,
			"compositionstart",
			() => {
				composing = true;
				clearTimeout(restTimer);
				if (ta.value === SEED) ta.value = "";
			},
			true,
		),
		on(ta, "compositionend", () => {
			composing = false;
			sweep();
		}),
		on(ta, "keyup", sweep),
		on(ta, "input", sweep),
		on(ta, "paste", sweep),
		// xterm empties the field on blur; and a focus that finds text in it is xterm's Linux PRIMARY selection
		// (`onLinuxMouseSelection` fills the field, focuses it and selects it): `armRest` leaves that one alone.
		on(ta, "focus", armRest),
	];
	// The terminal is usually focused already by the time this runs.
	if (document.activeElement === ta) armRest();
	return {
		composing: () => composing,
		stop: () => {
			clearTimeout(sweepTimer);
			clearTimeout(restTimer);
			offs.forEach((off) => off());
		},
	};
}
