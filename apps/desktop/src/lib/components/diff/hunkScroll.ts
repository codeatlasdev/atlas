/**
 * One sideways position per hunk. The list is windowed and a hunk is several tables (`diffRows`), each in its own
 * scroller: they move as one, and a table that mounts later comes in where the others are.
 */
export function createHunkScroll(label?: string) {
	const hunks = new Map<string, { left: number; nodes: Set<HTMLElement> }>();
	return (node: HTMLElement, key: string) => {
		let h = hunks.get(key);
		if (!h) hunks.set(key, (h = { left: 0, nodes: new Set() }));
		h.nodes.add(node);
		// Side by side the two halves do not scroll: their text moves by `--x` (SplitTable).
		const shift = (el: HTMLElement) =>
			el.classList.contains("side-by-side") && el.style.setProperty("--x", `${h.left}px`);
		node.scrollLeft = h.left;
		shift(node);
		const onscroll = () => {
			if (node.scrollLeft === h.left) return;
			h.left = node.scrollLeft;
			for (const other of h.nodes) {
				if (other !== node) other.scrollLeft = h.left;
				shift(other);
			}
		};
		node.addEventListener("scroll", onscroll, { passive: true });
		// Reachable by keyboard only while there is something to reach. Read in the observer: layout is done there.
		const resized = new ResizeObserver(() => {
			const over = node.scrollWidth > node.clientWidth + 1;
			if (over) {
				node.tabIndex = 0;
				if (label) node.setAttribute("aria-label", label);
			} else {
				node.removeAttribute("tabindex");
				node.removeAttribute("aria-label");
			}
		});
		resized.observe(node);
		if (node.firstElementChild) resized.observe(node.firstElementChild);
		return {
			destroy() {
				resized.disconnect();
				node.removeEventListener("scroll", onscroll);
				h.nodes.delete(node);
			},
		};
	};
}
