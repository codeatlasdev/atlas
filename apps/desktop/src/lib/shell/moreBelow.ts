/**
 * Marks a dialog's content with `data-more` while some of it is below the fold of the dialog's body, which scrolls: the
 * fade of `.more-below` (app.css) then says so. A footer or a rounded edge that cuts between two rows says nothing.
 */
export function moreBelow(content: HTMLElement) {
	const body = content.parentElement!;
	const measure = () =>
		content.toggleAttribute("data-more", body.scrollHeight - body.scrollTop - body.clientHeight > 2);
	const watch = new ResizeObserver(measure);
	watch.observe(body);
	watch.observe(content);
	body.addEventListener("scroll", measure, { passive: true });
	measure();
	return () => {
		watch.disconnect();
		body.removeEventListener("scroll", measure);
	};
}
