/**
 * The maths of the GPU terminal's scrollbar (`TermScrollbar.svelte`). Positions are lines up from the live bottom
 * (`offset`, 0 = bottom, `max` = oldest line), as `term://scrolled` and `term_scroll_to` speak.
 */

/** A drag of `dy` px down a track of `height` px that started at `from`: the thumb follows the pointer. */
export function dragOffset(from: number, dy: number, height: number, rows: number, max: number): number {
	const perPx = (max + rows) / Math.max(1, height);
	return Math.min(max, Math.max(0, Math.round(from - dy * perPx)));
}

/** Where a key takes the view, as `term_scroll_to`'s `to`; `null`: not a scrollbar key. */
export function keyScroll(key: string, offset: number, max: number) {
	switch (key) {
		case "ArrowUp":
			return { offset: Math.min(max, offset + 1) };
		case "ArrowDown":
			return { offset: Math.max(0, offset - 1) };
		case "PageUp":
			return "pageUp";
		case "PageDown":
			return "pageDown";
		case "Home":
			return "top";
		case "End":
			return "bottom";
		default:
			return null;
	}
}
