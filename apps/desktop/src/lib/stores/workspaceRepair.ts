/**
 * The page's one layout repair on demand. What a saved document must hold is mended as it is loaded, by the rules in
 * `crates/atlas-core/src/state/workspace.rs`.
 */
import { homeOf, windowTabs } from "#lib/stores/windows.ts";
import type { Doc } from "#lib/stores/workspaceTypes.ts";

/**
 * One pane with every tab of the project's window, no splits and no bottom dock: the Workbench card's way out of a
 * layout that cannot be drawn.
 */
export function resetLayout(doc: Doc, worktreeId: string) {
	const home = homeOf(doc, worktreeId);
	const id = `${home}~reset`;
	const tabs = windowTabs(doc, home);
	for (const t of tabs) t.groupId = id;
	const order = tabs.map((t) => t.id);
	doc.groups = doc.groups.filter((g) => g.worktreeId !== home);
	doc.groups.push({ id, worktreeId: home, activeTab: order[0] ?? null, order });
	doc.layouts[home] = { type: "leaf", group: id };
	doc.focusedGroup[home] = id;
	delete doc.bottomGroup[home];
}
