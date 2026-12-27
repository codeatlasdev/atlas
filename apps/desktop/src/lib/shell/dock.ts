/** The project strip at the bottom of the sidebar: one line that scrolls (`SpaceDots.svelte`). */

/** Width of the soft edge that says there is more on that side. */
export const EDGE = 24;

/** `scrollLeft` that shows `item` clear of both soft edges, moving only as far as needed. */
export function revealAt(
	view: { scrollLeft: number; clientWidth: number; scrollWidth: number },
	item: { offsetLeft: number; offsetWidth: number },
): number {
	const from = item.offsetLeft + item.offsetWidth + EDGE - view.clientWidth;
	const to = item.offsetLeft - EDGE;
	const at = Math.min(Math.max(view.scrollLeft, from), to);
	return Math.min(Math.max(at, 0), Math.max(view.scrollWidth - view.clientWidth, 0));
}
