/**
 * The page's one layout repair on demand. What a saved document must hold is mended as it is loaded, by the rules in
 * `crates/atlas-core/src/state/workspace.rs`.
 */
import type { Doc } from "#lib/stores/workspaceTypes.ts";

/**
 * One pane with every tab of the worktree, no splits and no bottom dock: the Workbench card's way out of a layout that
 * cannot be drawn.
 */
export function resetLayout(doc: Doc, worktreeId: string) {
	const id = `${worktreeId}~reset`;
	const tabs = doc.tabs.filter((t) => t.worktreeId === worktreeId);
	for (const t of tabs) t.groupId = id;
	const order = tabs.map((t) => t.id);
	doc.groups = doc.groups.filter((g) => g.worktreeId !== worktreeId);
	doc.groups.push({ id, worktreeId, activeTab: order[0] ?? null, order });
	doc.layouts[worktreeId] = { type: "leaf", group: id };
	doc.focusedGroup[worktreeId] = id;
	delete doc.bottomGroup[worktreeId];
}
