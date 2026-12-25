/**
 * The maths of the GPU terminal's scrollbar (`TermScrollbar.svelte`). Positions are lines up from the live bottom
 * (`offset`, 0 = bottom, `max` = oldest line), as `term://scrolled` and `term_scroll_to` speak.
 */

/** The thumb the renderer draws (`atlas_term` `render/mod.rs`) on a strip `height` px tall. */
function thumb(height: number, offset: number, rows: number, max: number) {
	const track = height - 6;
	const h = Math.max((track * rows) / (max + rows), 28);
	return { y: 3 + (track - h) * (1 - offset / Math.max(1, max)), h, travel: Math.max(1, track - h) };
}

/** A press at `y`: beside the thumb it pages towards it, as in macOS; `null`: on the thumb, so it drags. */
export function trackClick(y: number, height: number, offset: number, rows: number, max: number) {
	const t = thumb(height, offset, rows, max);
	return y < t.y ? "pageUp" : y > t.y + t.h ? "pageDown" : null;
}

/** A drag of `dy` px that started at `from`: the thumb stays under the pointer. */
export function dragOffset(from: number, dy: number, height: number, rows: number, max: number): number {
	const { travel } = thumb(height, from, rows, max);
	return Math.min(max, Math.max(0, Math.round(from - (dy * max) / travel)));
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

/** Is the pointer at `x` on the strip at the right edge of a terminal ending at `right`, where its thumb lives? */
export const nearEdge = (x: number, right: number) => x >= right - 14 && x <= right;
