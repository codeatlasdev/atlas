/**
 * The bottom-right corner of the window holds transient cards (toasts, error toasts, the action-result chip, the
 * Getting started checklist, suggestions). They are children of one fixed flex column per layer: the page's
 * (`#atlas-corner`, `CornerStack.svelte`) and one inside each modal that has cards of its own. What is in them, in which order and which card folds is decided by `planCorner`
 * (`cornerPlan.ts`, state in `corner.svelte.ts`), and every card is a `CornerCard`.
 */

/** Distance of the column from the window's right and bottom edges (narrow windows use `CORNER_MARGIN_NARROW`). */
export const CORNER_MARGIN = 16;
/** The same on a narrow window, where the column is a full-width bottom sheet. */
export const CORNER_MARGIN_NARROW = 8;
/** Space between two stacked cards. */
export const CORNER_GAP = 8;
/** Width of every card; narrower windows get the full width minus the margins. */
export const CORNER_WIDTH = 360;
/** Padding the column carries so its scrolling does not clip the cards' shadows (offset by the same amount). */
export const CORNER_BLEED = 20;

/** Id of the container every corner card mounts into. */
export const CORNER_ID = "atlas-corner";

/** The class of every column, the page's and a modal's. */
export const COLUMN_CLASS = "corner-column";

const columns = new WeakMap<HTMLElement, HTMLElement>();

/**
 * The column of a layer; a modal's is made the first time a card needs it, inside the dialog (outside it everything is
 * inert) and in the top layer (`popover`), where no transform or clipping of the dialog reaches it. Without a corner
 * (tests of a card alone, the tray page) there is none and a card stays where it is.
 */
export function columnFor(layer: HTMLElement | null): HTMLElement | null {
	const page = document.getElementById(CORNER_ID);
	if (!layer || !page) return page;
	let column = columns.get(layer);
	if (column?.parentElement !== layer) {
		column = document.createElement("div");
		column.className = page.className;
		column.style.cssText = page.style.cssText;
		column.setAttribute("role", "region");
		column.setAttribute("aria-label", page.getAttribute("aria-label")!);
		column.popover = "manual";
		layer.append(column);
		column.showPopover();
		columns.set(layer, column);
	}
	return column;
}

/**
 * Svelte action: moves the node into its layer's column (the node keeps its component, reactivity and transitions;
 * only its DOM parent changes) and out again on destroy. Without a corner it stays in place.
 */
export function corner(node: HTMLElement, layer: HTMLElement | null = null) {
	const host = columnFor(layer);
	if (!host) return;
	host.append(node);
	return {
		update: (to: HTMLElement | null) => void columnFor(to)?.append(node),
		destroy: () => node.remove(),
	};
}
