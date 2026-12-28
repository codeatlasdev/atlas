/**
 * Corner cards float over the bottom right of the window. A control that lives there (the terminal's "Jump to bottom",
 * a chat's message box) lifts the column above itself while it is shown, so a toast never takes its clicks. Apart from
 * `cornerStack.ts` so that only the chunks with such a control carry it.
 */
import { CORNER_GAP, CORNER_ID, CORNER_MARGIN, CORNER_WIDTH } from "./cornerStack.ts";

const lifts = new Map<Element, number>();

/** How far from the window's bottom the column has to start to stay above `r`; 0 when it does not reach it. */
function liftFor(r: DOMRect): number {
	const reached =
		r.width > 0 &&
		r.left < window.innerWidth &&
		r.right > window.innerWidth - CORNER_MARGIN - CORNER_WIDTH &&
		r.top > window.innerHeight / 2;
	return reached ? window.innerHeight - r.top + CORNER_GAP : 0;
}

function apply() {
	const column = document.getElementById(CORNER_ID);
	const lift = `${Math.max(0, ...lifts.values())}px`;
	if (!column || column.style.getPropertyValue("--corner-lift") === lift) return;
	column.style.setProperty("--corner-lift", lift);
	// The cards moved without a node changing: the hit map has to be told.
	document.dispatchEvent(new Event("cardsmoved"));
}

/** Svelte action. `shown` is false while the control's pane is not the visible one (it keeps its box then). */
export function keepClearOfCorner(node: HTMLElement, shown: boolean) {
	const measure = () => {
		lifts.set(node, shown ? liftFor(node.getBoundingClientRect()) : 0);
		apply();
	};
	// The pane resizing moves the control without resizing it; a message box grows without its pane changing.
	const ro = new ResizeObserver(measure);
	ro.observe(node.parentElement!);
	ro.observe(node);
	window.addEventListener("resize", measure);
	measure();
	return {
		update(next: boolean) {
			shown = next;
			measure();
		},
		destroy() {
			ro.disconnect();
			window.removeEventListener("resize", measure);
			lifts.delete(node);
			apply();
		},
	};
}
