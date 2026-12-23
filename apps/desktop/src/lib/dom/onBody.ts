/**
 * `use:onBody`: the element lives on `<body>`, out of every containing block, clip and stacking context of where it
 * is written, for something positioned in viewport coordinates.
 */
export function onBody(node: HTMLElement) {
	document.body.append(node);
	return { destroy: () => node.remove() };
}
