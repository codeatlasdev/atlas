/** The sidebar's selection (`store.selected`) and the workspace's (`ws.doc.selected`) are one choice. */
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

// A tab of another copy of the project got the focus: that copy is the one looked at, in both.
ws.onLook = (id) => (store.selected = id);

/**
 * Keep the workspace on the sidebar's selection. With none yet (the app just opened) the worktree saved in the
 * workspace comes back, else the first project: picking the first one straight away lost the saved place, and switching
 * away from it during the first render broke the tab strip.
 */
export function followSelection(): void {
	if (!ws.loaded || !store.loaded) return;
	if (!store.selected) {
		const saved = store.projects.find((p) => p.id === ws.doc.selected);
		store.selected = saved?.id ?? store.sorted.find((p) => !p.parent)?.id ?? null;
	}
	const id = store.selected;
	if (!id || !ws.worktree(id)) return;
	if (ws.doc.selected !== id) ws.select(id);
	ws.ensureLayout(id);
	ws.ensurePanel(id);
}

/**
 * The worktree a space's layer renders: the workspace's selection on the current layer, but only once it belongs to
 * that space (the two selections change one after the other), else the sidebar's; a neighbour shows where it would land.
 */
export function layerWorktree(
	current: boolean,
	saved: { id: string; repoId: string } | undefined,
	space: string,
	chosen: string | null,
	landing: string,
): string | null {
	if (!current) return landing;
	return saved?.repoId === space ? saved.id : chosen;
}
