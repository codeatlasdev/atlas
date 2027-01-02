/**
 * Follows the modals for the corner (`corner.svelte.ts`): which one is on top, and, when one closes, where its cards
 * go. A closing dialog stays painted in the top layer while it fades, above everything outside it; its column is shown
 * again (on top of it) and keeps its cards until the dialog is gone, so they do not blink, and the page's cards under
 * the fading scrim do not move.
 */
import { layers } from "@codeatlasdev/ui";
import { untrack } from "svelte";
import { columnFor } from "./cornerStack.ts";
import { covers } from "./cover.ts";
import { corner } from "./corner.svelte.ts";

/**
 * The layer the person is working in: a modal dialog of the kit, else the newest cover. `blocks` is false only inside
 * the dialog on top, and it comes first in the page's order.
 */
const topLayer = (): HTMLElement | undefined =>
	(layers.modalOpen ? [...document.querySelectorAll("dialog")].find((d) => !layers.blocks(d)) : undefined) ??
	covers.at(-1);

/** Still a layer: a closed or inert dialog is not, a cover is while it is mounted. */
const stillUp = (layer: HTMLElement) =>
	layer instanceof HTMLDialogElement
		? layer.isConnected && layer.open && !layer.inert
		: covers.includes(layer);

/** Run `gone` once `layer` is no longer painted: removed, closed, or out of the top layer. */
function whenGone(layer: HTMLElement, gone: () => void) {
	if (!(layer instanceof HTMLDialogElement)) return gone();
	const painted = () => layer.isConnected && layer.open && layer.matches(":popover-open");
	if (!painted()) return gone();
	const watch = new MutationObserver(() => {
		if (painted()) return;
		watch.disconnect();
		gone();
	});
	watch.observe(layer, { attributes: true });
	watch.observe(layer.parentNode!, { childList: true });
}
/** Svelte attachment of the corner: keeps its layers in step for as long as it is mounted. */
export function followModals() {
	/** The open modals, bottom to top. */
	let open: HTMLElement[] = [];
	const sync = () => {
		const top = topLayer();
		const at = top ? open.indexOf(top) : -1;
		const next = !top ? [] : at < 0 ? [...open.filter(stillUp), top] : open.slice(0, at + 1);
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
	// The kit says `layerchange` from inside its own effect: what a listener reads there becomes that effect's
	// dependency, and the effect that opens a layer would run again on every change it makes, for ever (#1531).
	const follow = () => untrack(sync);
	follow();
	document.addEventListener("layerchange", follow);
	return () => document.removeEventListener("layerchange", follow);
}
