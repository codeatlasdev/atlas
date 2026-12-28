/** Owns: the viewer's zoom steps (activity.md R5): 1 to 8, by 1.25. */
export const zoomed = (zoom: number, step: 1 | -1) =>
	Math.min(8, Math.max(1, step > 0 ? zoom * 1.25 : zoom / 1.25));
