/**
 * Keeps an element of the page usable while a modal is open (#1525). `showModal()` paints over everything outside the
 * dialog and makes it inert, whatever its z-index: a toast raised from a dialog was under the scrim and could not be
 * pressed. The element moves into the topmost dialog, in the top layer (`popover="manual"`), and goes back to where it
 * was declared when the last one closes, staying in the top layer. Its CSS undoes what the browser gives a `[popover]`.
 *
 * The kit does the same for its own Toaster but does not export it (codeatlasdev/ui#3078): delete this when it does.
 */
import { layers } from "@codeatlasdev/ui";
import { untrack } from "svelte";

/** The dialog the person is working in. `blocks` is false only inside it, and it comes first in the page's order. */
const topDialog = () =>
	layers.modalOpen ? [...document.querySelectorAll("dialog")].find((d) => !layers.blocks(d)) : undefined;

export function overModal(node: HTMLElement) {
	let home: Comment | undefined;
	const sync = () => {
		const host = topDialog();
		if (host) {
			// Its parent, not `contains`: back from a nested dialog, the element must leave that one for the outer one.
			if (node.parentElement === host) return;
			if (!home) {
				home = document.createComment("over-modal");
				node.before(home);
			}
			host.append(node);
			node.popover = "manual";
			if (node.isConnected) node.showPopover();
		} else if (home) {
			home.replaceWith(node);
			home = undefined;
			// The dialog stays painted in the top layer while it fades out: home, but still above it. Out of the top
			// layer the card blinked behind the closing dialog. Moving a popover hides it, hence the show.
			if (node.isConnected) node.showPopover();
		}
	};
	untrack(sync);
	document.addEventListener("layerchange", sync);
	return () => {
		document.removeEventListener("layerchange", sync);
		// Its owner removes it: the marker goes, and so does the element if a dialog was holding it.
		if (!home) return;
		home.remove();
		node.remove();
	};
}
