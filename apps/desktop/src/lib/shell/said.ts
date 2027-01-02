/**
 * Where an action is answered. The rule: feedback of an action on a thing appears AT that thing (the button that copied
 * says "Copied" with a check); a corner card is only for what has no place on screen or can be undone (`toast`, `marked`).
 * `said` puts the words by the control that was just pressed, in its layer (a dialog or a full-window cover), and takes
 * them away by itself, or at once when that control moves, hides or leaves. With no control to stand by, the corner says
 * it.
 */
import { clock } from "#lib/clock.svelte.ts";
import { marked, type Mark, type Verb } from "./notice.svelte.ts";

const STAYS_MS = 1600;
/** A press older than this is not what is being answered. */
const FRESH_MS = 30_000;
const GAP = 6;
const CONTROL = "button, a[href], summary, [role=button], [role=menuitem]";
const LAYER = "dialog, [role=dialog][aria-modal=true], [data-cover]";

/** The last things pressed, newest last: a menu's item is gone by the time its action ends, its trigger is not. */
let pressed: { el: Element; at: number }[] = [];

function note(target: EventTarget | null) {
	if (!(target instanceof Element)) return;
	const el = target.closest(CONTROL) ?? target;
	pressed = [...pressed.filter((p) => p.el !== el).slice(-2), { el, at: Date.now() }];
}

if (typeof document !== "undefined") {
	document.addEventListener("pointerdown", (e) => note(e.target), true);
	// A press with no pointer: a screen reader's, a script's.
	document.addEventListener("click", (e) => note(e.target), true);
	document.addEventListener(
		"keydown",
		(e) => {
			// A shortcut acts where the keyboard is; Enter and Space press what has the focus.
			if (e.key === "Enter" || e.key === " " || e.metaKey || e.ctrlKey) {
				const at = document.activeElement;
				if (at && at !== document.body && at.matches(CONTROL)) note(at);
				else if (e.metaKey || e.ctrlKey) pressed = [];
			}
		},
		true,
	);
}

const seen = (el: Element) =>
	el.isConnected &&
	!el.closest("[inert]") &&
	(el.checkVisibility?.({ visibilityProperty: true, opacityProperty: false }) ?? true);

function anchor(): Element | undefined {
	const now = Date.now();
	return pressed.findLast((p) => now - p.at < FRESH_MS && seen(p.el))?.el;
}

let up: { node: HTMLElement; end: () => void } | undefined;

function show(words: string, by: Element) {
	up?.end();
	const node = document.createElement("div");
	node.className = "atlas-said";
	node.dataset.said = "";
	node.dataset.nativeCover = "cut";
	node.setAttribute("role", "status");
	node.popover = "manual";
	const check = document.createElement("span");
	check.setAttribute("aria-hidden", "true");
	check.textContent = "✓";
	node.append(check, words);
	(by.closest(LAYER) ?? document.body).append(node);
	node.showPopover?.();

	const from = by.getBoundingClientRect();
	const { offsetWidth: w, offsetHeight: h } = node;
	const left = Math.max(GAP, Math.min(from.left + (from.width - w) / 2, window.innerWidth - w - GAP));
	const above = from.top - h - GAP;
	node.style.left = `${left}px`;
	node.style.top = `${above >= GAP ? above : from.bottom + GAP}px`;

	const until = Date.now() + STAYS_MS;
	// Nothing announces "the control went away": a scroll, a tab, a closed dialog. Look while the words are up.
	const look = clock.every(80, () => {
		const now = by.getBoundingClientRect();
		if (Date.now() >= until || !seen(by) || now.top !== from.top || now.left !== from.left) end();
	});
	const end = () => {
		look();
		node.remove();
		if (up?.node === node) up = undefined;
	};
	up = { node, end };
}

/** "Copied", "Saved", "Sent": by the control that did it; in the corner only when there is none. */
export function said(words: string, mark: Mark | Verb = "copied"): void {
	const by = anchor();
	if (by) show(words, by);
	else marked(mark).success(words);
}
