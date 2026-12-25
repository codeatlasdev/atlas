/**
 * A native view riding a two-finger swipe (#1466). The pagers mark each element they slide with its place in the slide;
 * a terminal inside one stays on screen: the page sends its RESTING rect and the mark once, and Rust moves its layer on
 * every tick of the engine (`term/ride.rs`). Nothing crosses IPC per frame and no picture of a view is ever taken.
 */

const ATTR = "data-ride";

export interface RideMark {
	/** The engine's zone, its id and the gesture's generation: what Rust matches the engine's frames by. */
	zone: string;
	id: string | null;
	seq: number;
	/** Pages from the one the gesture began on: 0 = it, ±1 = the neighbour. */
	offset: number;
}

/** Mark `el`, a page in a slide. Unchanged marks write nothing (the surfaces re-sync on every write). */
export function markRide(el: HTMLElement, mark: RideMark) {
	const value = JSON.stringify(mark);
	if (el.getAttribute(ATTR) !== value) el.setAttribute(ATTR, value);
}

export const unmarkRide = (el: Element) => el.removeAttribute(ATTR);

export const RIDE_ATTR = ATTR;

/** How far a slid element is from where it rests, in CSS px (the pagers only ever `translate3d` along x). */
export function slid(el: Element): number {
	const m = /^translate3d\((-?[\d.]+)px/.exec((el as HTMLElement).style.transform);
	return m ? Number(m[1]) : 0;
}

export interface Riding {
	mark: RideMark;
	/** `slid` of the marked element. */
	dx: number;
	/** The box the slide is seen through (CSS px): the marked element's parent. */
	clip: DOMRect;
}

/** The slide `slot` is part of, or `null`: none, or `slot` is in a hidden tab that only travels inside its space. */
export function riding(slot: Element): Riding | null {
	const el = slot.closest(`[${ATTR}]`);
	const hidden = slot.closest(".pane.hidden");
	if (!el?.parentElement || (hidden && hidden !== el)) return null;
	return {
		mark: JSON.parse(el.getAttribute(ATTR)!),
		dx: slid(el),
		clip: el.parentElement.getBoundingClientRect(),
	};
}
