/**
 * Call `seen` once `node` is in front of the person: drawn inside the viewport, in a window that is showing and has the
 * keyboard. Returns how to stop waiting.
 */
export function whenOnScreen(node: Element, seen: () => void): () => void {
	let inView = false;
	let done = false;
	const stop = () => {
		done = true;
		observer.disconnect();
		window.removeEventListener("focus", check);
		document.removeEventListener("visibilitychange", check);
	};
	function check() {
		if (done || !inView || document.visibilityState !== "visible" || !document.hasFocus()) return;
		stop();
		seen();
	}
	const observer = new IntersectionObserver(
		(entries) => {
			inView = entries.some((e) => e.isIntersecting);
			check();
		},
		{ threshold: 0.6 },
	);
	observer.observe(node);
	window.addEventListener("focus", check);
	document.addEventListener("visibilitychange", check);
	return stop;
}
