/**
 * The corner's one motion: a card fades and settles in (`cornerFlow`), fades out of the flow, and every card that
 * had to move glides to its new place (FLIP: the layout jumps first, then each card animates from where it was).
 * Reduce motion: nothing animates, the layout simply changes. Nothing here touches the page underneath: the corner
 * is its own fixed column.
 */
import { cubicIn, cubicOut } from "svelte/easing";
import type { TransitionConfig } from "svelte/transition";
import { flipStart } from "./cornerPlan.ts";
import { COLUMN_CLASS, CORNER_ID } from "./cornerStack.ts";

export const ENTER_MS = 220;
export const LEAVE_MS = 150;
export const GLIDE_MS = 220;
/** Offset a card travels while it fades in or out. */
const TRAVEL_PX = 8;

/** The user's OS setting, read when an animation starts so changing it takes effect without a restart. */
export function reducedMotion(): boolean {
	return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** The wrapper `CornerCard` puts around a card: the unit that is placed, measured and glided. */
function slotOf(node: Element): HTMLElement | null {
	return node.closest<HTMLElement>("[data-corner-card]");
}

/**
 * A leaving card stops taking room at once (so the others glide into the gap while it fades) but stays where it is
 * until the fade ends. It reads no layout: a card can leave in the frame a swipe commits, with the DOM just changed,
 * where one `offsetTop` is a synchronous layout of the whole window. The column grows up from its bottom, so the
 * height the card rested at (`rested`, recorded after each layout) is all it takes; the column's bleed is its sides.
 */
function leaveFlow(slot: HTMLElement) {
	slot.dataset.leaving = "";
	const at = rested.get(slot);
	// A card that left before it was ever laid out has no place to hold: it fades where it is.
	if (at !== undefined) {
		slot.style.position = "absolute";
		if (at.top) slot.style.top = `${-at.from}px`;
		else slot.style.bottom = `${at.from}px`;
		slot.style.left = slot.style.right = "var(--corner-bleed)";
		slot.style.width = "auto";
	}
	slot.style.pointerEvents = "none";
}

/** Back before its fade ended (Svelte keeps the same element): it takes its room in the column again. */
function stay(slot: HTMLElement) {
	delete slot.dataset.leaving;
	for (const property of ["position", "top", "bottom", "left", "right", "width", "pointer-events"])
		slot.style.removeProperty(property);
}

/** Svelte transition for the card inside a slot; use as `in:cornerFlow|global` and `out:cornerFlow={{ out: true }}|global`. */
export function cornerFlow(node: Element, { out = false }: { out?: boolean } = {}): TransitionConfig {
	const slot = slotOf(node);
	if (out && slot) leaveFlow(slot);
	else if (slot?.dataset.leaving !== undefined) stay(slot);
	requestFlip();
	if (reducedMotion()) return { duration: 0 };
	return {
		duration: out ? LEAVE_MS : ENTER_MS,
		easing: out ? cubicIn : cubicOut,
		css: (t, u) => `opacity: ${t}; transform: translateY(${u * TRAVEL_PX}px) scale(${1 - u * 0.03});`,
	};
}

/**
 * Where each card rested the last time the corner was laid out, measured from the edge its column hangs from: the
 * distance of its bottom edge from the column's, or, in a column hung from the top of a chat, minus its distance down.
 */
const rested = new WeakMap<Element, { from: number; top: boolean }>();
let queued = false;
/** A card that grows moves the ones above it without a new order: a column's size changes, after layout. */
const watched = new WeakSet<HTMLElement>();
let sizes: ResizeObserver | undefined;

function watch(host: HTMLElement) {
	if (watched.has(host) || typeof ResizeObserver !== "function") return;
	watched.add(host);
	sizes ??= new ResizeObserver((changed) => {
		for (const { target } of changed) {
			const column = target as HTMLElement;
			for (const el of column.querySelectorAll<HTMLElement>(RESTING)) rested.set(el, restOf(column, el));
		}
		moved();
	});
	sizes.observe(host);
}

/** Cards moved: a new order or a card that grows adds and removes no node, so the hit map has to be told. */
const moved = () => document.dispatchEvent(new Event("cardsmoved"));

/** The cards that take room in the column. */
const RESTING = "[data-corner-card]:not([data-leaving])";

function restOf(host: HTMLElement, el: HTMLElement) {
	const top = host.hasAttribute("data-corner-top");
	return { from: top ? -el.offsetTop : host.offsetHeight - (el.offsetTop + el.offsetHeight), top };
}

/** Lay out is done (or about to be): glide whatever moved. Coalesced to once per microtask, before paint. */
export function requestFlip() {
	if (queued) return;
	queued = true;
	queueMicrotask(flip);
}

/** The vertical offset a card still shows from a glide in progress. */
function shownOffset(el: HTMLElement): number {
	const t = getComputedStyle(el).transform;
	return t && t !== "none" && typeof DOMMatrix === "function" ? new DOMMatrix(t).m42 : 0;
}

function flip() {
	queued = false;
	const hosts = document.querySelectorAll<HTMLElement>(`#${CORNER_ID}, .${COLUMN_CLASS}`);
	if (!hosts.length) return;
	moved();
	const animate = !reducedMotion();
	for (const host of hosts) {
		watch(host);
		for (const el of host.querySelectorAll<HTMLElement>(RESTING)) {
			const now = restOf(host, el);
			const was = rested.get(el);
			rested.set(el, now);
			// A column that changed edges went somewhere else altogether: nothing to glide from.
			if (!animate || was?.top !== now.top || typeof el.animate !== "function") continue;
			const from = flipStart(was.from, now.from, shownOffset(el));
			if (from === 0) continue;
			for (const a of el.getAnimations?.() ?? []) a.cancel();
			el.animate([{ transform: `translateY(${from}px)` }, { transform: "none" }], {
				duration: GLIDE_MS,
				easing: "cubic-bezier(0.2, 0.8, 0.2, 1)",
			});
		}
	}
}
