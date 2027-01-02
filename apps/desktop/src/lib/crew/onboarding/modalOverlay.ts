import { cover } from "#lib/shell/cover.ts";

/**
 * Svelte action for a full-window modal layer rendered inside the app tree (the crew onboarding). Two things make the
 * app behind it truly behind it: the node moves to `<body>` (out of the stacking contexts of the shell, whose rail and
 * title bar sit above any z-index of a descendant, which let "Board ⇧⌘C" and "Workspaces ⇧⌘B" show over the overlay),
 * and every other child of `<body>` becomes `inert` (no hover, no tooltip, no focus, no clicks, hidden from assistive
 * technology) until the layer goes away. What was inert before stays inert afterwards.
 *
 * Teardown removes the node itself. Svelte removes a block's DOM by walking siblings from the block's first node, and
 * only then runs the teardown of the actions inside it, so a node that lives in `<body>` is never on that walk. Putting
 * it back "where Svelte finds it" is wrong: its old next sibling is gone by then, and `insertBefore` against a removed
 * node throws `NotFoundError` ("The object can not be found here.", #849), which replaced the whole app with the error
 * boundary when the crew setup was skipped.
 */
export function modalOverlay(node: HTMLElement) {
	document.body.append(node);
	const layer = cover(node);
	const made: Element[] = [];
	for (const el of Array.from(document.body.children)) {
		if (el === node || el.hasAttribute("inert")) continue;
		el.setAttribute("inert", "");
		made.push(el);
	}
	return {
		destroy() {
			for (const el of made) el.removeAttribute("inert");
			layer.destroy();
			node.remove();
		},
	};
}
