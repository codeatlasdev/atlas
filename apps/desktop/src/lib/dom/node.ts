/** What an element does as it enters the page. */

/**
 * `use:onBody`: the element lives on `<body>`, out of every containing block, clip and stacking context of where it
 * is written, for something positioned in viewport coordinates.
 */
export function onBody(node: HTMLElement) {
	document.body.append(node);
	return { destroy: () => node.remove() };
}

/**
 * `{@attach takeFocus}`: for a field that opens while what opened it stays on the page. `autofocus` is not enough
 * there: Svelte gives the focus only when nothing has it, and the button, tab or terminal behind still does.
 */
export function takeFocus(node: HTMLElement) {
	node.focus();
}
