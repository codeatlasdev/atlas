/**
 * Owns: the widths the rows of a thread read, with one observer for all. Svelte's `bind:clientWidth` also reports a row
 * that left the page (as zero), and that write lands while the row's blocks are being destroyed: in a production build
 * `each` then reads a list that is gone and the whole view stops (svelte 5.61 to 5.63).
 */
export function widths() {
	const wanted = new WeakMap<Element, (width: number) => void>();
	let observer: ResizeObserver | undefined;
	return (set: (width: number) => void) => (node: HTMLElement) => {
		if (typeof ResizeObserver === "undefined") return;
		observer ??= new ResizeObserver((entries) => {
			for (const { target } of entries)
				if (target.isConnected && target.clientWidth) wanted.get(target)?.(target.clientWidth);
		});
		wanted.set(node, set);
		observer.observe(node);
		return () => {
			wanted.delete(node);
			observer!.unobserve(node);
		};
	};
}

/** An attachment: `set` hears the element's width while it is in the page. */
export const widthOf = widths();
