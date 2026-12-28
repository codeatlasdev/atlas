/** Owns: whether an element is on screen. Gone from the page counts as not: the thread drops rows far from the view. */
export const inView = (say: (seen: boolean) => void) => (node: Element) => {
	say(true);
	if (typeof IntersectionObserver === "undefined") return () => say(false);
	const watch = new IntersectionObserver((entries) => say(entries.at(-1)!.isIntersecting));
	watch.observe(node);
	return () => {
		watch.disconnect();
		say(false);
	};
};
