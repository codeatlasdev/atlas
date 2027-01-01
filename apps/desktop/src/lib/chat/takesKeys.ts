/** Where the next key belongs to what has the focus: a field being written in, a tab list walked by keys, a dialog. */
const KEEPS =
	"input, textarea, select, [contenteditable], [role=tab], [role=dialog], [role=dialog] *, [role=menu], [role=menu] *";

/** A message box that came to the front takes the next key, as a terminal does. Returns how to take that back. */
export function takesKeys(box: { focus(): void }): () => void {
	const frame = requestAnimationFrame(() => {
		const at = document.activeElement;
		if (at?.matches(KEEPS) && at.checkVisibility?.({ visibilityProperty: true }) !== false) return;
		box.focus();
	});
	return () => cancelAnimationFrame(frame);
}
