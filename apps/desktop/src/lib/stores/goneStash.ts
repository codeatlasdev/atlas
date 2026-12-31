/**
 * What the workspace held for a worktree that left the registry (tabs, history, and the window of a project whose main
 * checkout left), set aside so an Undo (or the same folder added again) brings it back.
 */
import type { Doc, GoneWorktree } from "#lib/stores/workspaceTypes.ts";
import { dropIfEmpty, homeOf, placeLoose } from "#lib/stores/windows.ts";

/** Stashes kept; the oldest goes first. */
export const GONE_KEPT = 200;

const PER_COPY = ["diffComments", "commitDrafts", "urlHistory"] as const;
const PER_WINDOW = ["layouts", "focusedGroup", "bottomGroup", "recentTabs"] as const;

/**
 * Set aside what `ids` hold, all of them before any is removed: the window of a project is whole only then.
 * Nothing worth keeping, nothing stored.
 */
export function stash(doc: Doc, ids: string[], now = Date.now()) {
	for (const id of ids) {
		const worktree = doc.worktrees.find((w) => w.id === id);
		const tabs = doc.tabs.filter((t) => t.worktreeId === id);
		const home = homeOf(doc, id);
		const closed = (doc.closed[home] ?? []).filter((c) => (c.worktreeId ?? home) === id);
		const worth =
			tabs.length ||
			closed.length ||
			doc.diffComments[id]?.length ||
			doc.commitDrafts[id] ||
			worktree?.comment;
		if (!worktree || !worth) continue;
		const kept: GoneWorktree = { at: now, worktree, tabs, groups: [], closed };
		for (const key of PER_COPY) if (doc[key][id] !== undefined) kept[key] = doc[key][id] as never;
		if (id === home) {
			kept.groups = doc.groups.filter((g) => g.worktreeId === home);
			for (const key of PER_WINDOW) if (doc[key][home] !== undefined) kept[key] = doc[key][home] as never;
		}
		doc.gone[id] = JSON.parse(JSON.stringify(kept)) as GoneWorktree;
	}
	const all = Object.keys(doc.gone);
	for (const old of all.sort((a, b) => doc.gone[a]!.at - doc.gone[b]!.at).slice(0, -GONE_KEPT))
		delete doc.gone[old];
}

/** Put stashed worktrees back: into the window of their project when it is there, else with the window they had. */
export function unstash(doc: Doc, ids: string[]) {
	const back = ids.flatMap((id) => {
		const kept = doc.gone[id];
		delete doc.gone[id];
		return kept && !doc.worktrees.some((w) => w.id === id) ? [kept] : [];
	});
	for (const { worktree, tabs } of back) {
		doc.worktrees.push(worktree);
		doc.tabs.push(...tabs);
	}
	for (const kept of back) {
		const { id } = kept.worktree;
		const home = homeOf(doc, id);
		for (const key of PER_COPY) if (kept[key] !== undefined) doc[key][id] = kept[key] as never;
		if (id === home && !doc.layouts[home]) {
			// Only the tabs still of these panes: a worktree that came back before its project has its own in another.
			const paneOf = new Map(doc.tabs.map((t) => [t.id, t.groupId]));
			for (const g of kept.groups) {
				const order = g.order.filter((t) => paneOf.get(t) === g.id);
				const activeTab = g.activeTab && order.includes(g.activeTab) ? g.activeTab : (order[0] ?? null);
				doc.groups.push({ ...g, order, activeTab });
			}
			for (const key of PER_WINDOW) if (kept[key] !== undefined) doc[key][home] = kept[key] as never;
			for (const g of kept.groups) dropIfEmpty(doc, g.id);
		}
		if (kept.closed?.length) {
			const mine = kept.closed.map((c) => ({ ...c, worktreeId: c.worktreeId ?? id }));
			doc.closed[home] = [...mine, ...(doc.closed[home] ?? [])];
		}
	}
	for (const home of new Set(back.map((k) => homeOf(doc, k.worktree.id)))) placeLoose(doc, home);
}
