/**
 * The full-window covers that are not the kit's dialogs (the picture viewer, the palette), oldest first. Each is a layer
 * of the corner (`cornerLayers.ts`): a notice raised while it is open is shown inside it, what was there before is under.
 */
export const covers: HTMLElement[] = [];

const changed = () => document.dispatchEvent(new Event("layerchange"));

/** Svelte action on the cover's own node. */
export function cover(node: HTMLElement) {
	node.setAttribute("data-cover", "");
	covers.push(node);
	// After the mount: what listens must not read inside the effect that made the node (#1531).
	queueMicrotask(changed);
	return {
		destroy() {
			covers.splice(covers.indexOf(node), 1);
			queueMicrotask(changed);
		},
	};
}
