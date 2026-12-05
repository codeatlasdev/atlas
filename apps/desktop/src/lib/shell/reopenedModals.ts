/**
 * A dialog opened again during its exit must be the modal it was (codeatlasdev/ui#1789).
 *
 * Kit 5.0 releases a closing `Dialog`, `AlertDialog`, `Drawer` or `Sheet` from modality the moment `open` turns false
 * (`modalLayer` -> `layer.release()`: `close()`, `inert = true`, `show()`), so the page answers clicks during the exit
 * fade. If the owner sets `open` back to `true` before the exit ends (a shortcut or a toggle pressed twice within
 * ~150-250 ms), `createPresence` keeps the same `<dialog>` and flips `data-state` back to `open`, but nothing undoes the
 * release: the dialog stays non-modal and `inert`, and nobody can use it.
 *
 * When a `dialog.ca-overlay` that was released (`inert`, no longer `:modal`) turns `open` again, this makes it modal again
 * and clears `inert`; the kit's focus then goes to the first control, as in a fresh open. It does not bring back what
 * `release()` also tore down (the layer's place in the stack, its scroll lock), which is why the kit has to fix this.
 *
 * Remove this module, its install in `shell/session.svelte.ts` and its test when a kit release makes a reopened dialog
 * modal itself (codeatlasdev/ui#1789) and `reopenedModals.test.ts` passes without it.
 */
const MODAL = "dialog.ca-overlay";

/** Make a released dialog that its owner opened again the modal it was. */
export function reclaim(dialog: HTMLDialogElement): void {
	if (!dialog.inert || dialog.matches(":modal")) return;
	dialog.inert = false;
	dialog.close();
	dialog.showModal();
	// `showModal()` focuses nothing when the button that reopened it held the focus: the kit's own open puts it on the panel.
	if (!dialog.contains(document.activeElement)) dialog.focus({ preventScroll: true });
}

/** Start watching the document; returns the teardown. */
export function reclaimReopenedModals(): () => void {
	const watch = new MutationObserver((records) => {
		for (const r of records) {
			const el = r.target as Element;
			if (el.matches(MODAL) && el.getAttribute("data-state") === "open") reclaim(el as HTMLDialogElement);
		}
	});
	watch.observe(document, { subtree: true, attributes: true, attributeFilter: ["data-state"] });
	return () => watch.disconnect();
}
