/**
 * Follows the modals for the corner (`corner.svelte.ts`): which one is on top, and, when one closes, where its cards
 * go. A closing dialog stays painted in the top layer while it fades, above everything outside it; its column is shown
 * again (on top of it) and keeps its cards until the dialog is gone, so they do not blink, and the page's cards under
 * the fading scrim do not move.
 */
import { layers } from "@codeatlasdev/ui";
import { untrack } from "svelte";
import { columnFor } from "./cornerStack.ts";
import { corner } from "./corner.svelte.ts";

/** The dialog the person is working in. `blocks` is false only inside it, and it comes first in the page's order. */
const topDialog = () =>
	layers.modalOpen ? [...document.querySelectorAll("dialog")].find((d) => !layers.blocks(d)) : undefined;

/** Run `gone` once `dialog` is no longer painted: removed, closed, or out of the top layer. */
function whenGone(dialog: HTMLDialogElement, gone: () => void) {
	const painted = () => dialog.isConnected && dialog.open && dialog.matches(":popover-open");
	if (!painted()) return gone();
	const watch = new MutationObserver(() => {
		if (painted()) return;
		watch.disconnect();
		gone();
	});
	watch.observe(dialog, { attributes: true });
	watch.observe(dialog.parentNode!, { childList: true });
}

/** Svelte attachment of the corner: keeps its layers in step for as long as it is mounted. */
export function followModals() {
	/** The open modals, bottom to top. */
	let open: HTMLDialogElement[] = [];
	const sync = () => {
		const top = topDialog();
		const at = top ? open.indexOf(top) : -1;
		const next = !top
			? []
			: at < 0
				? [...open.filter((d) => d.isConnected && d.open && !d.inert), top]
				: open.slice(0, at + 1);
		const closed = open.filter((d) => !next.includes(d));
		const before = open;
		open = next;
		corner.modal = top ?? null;
		for (const dialog of closed) {
			const under = before.slice(0, before.indexOf(dialog)).findLast((d) => next.includes(d)) ?? null;
			const column = dialog.querySelector<HTMLElement>(":scope > [popover].corner-column");
			// The dialog was just shown again, above its own column: back on top of it.
			if (column) {
				column.hidePopover();
				column.showPopover();
			}
			whenGone(dialog, () => {
				// Opened again while it was fading: its cards stay.
				if (!open.includes(dialog)) corner.fold(dialog, under && open.includes(under) ? under : corner.modal);
			});
		}
	};
	untrack(sync);
	document.addEventListener("layerchange", sync);
	return () => document.removeEventListener("layerchange", sync);
}
