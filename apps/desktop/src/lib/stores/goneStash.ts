/**
 * What the workspace held for a worktree that left the registry (tabs, layout, history), set aside so an
 * Undo (or the same folder added again) brings it back.
 */
import type { Doc, GoneWorktree } from "#lib/stores/workspaceTypes.ts";

/** Stashes kept; the oldest goes first. */
export const GONE_KEPT = 200;

const PER_WORKTREE = [
	"layouts",
	"focusedGroup",
	"bottomGroup",
	"recentTabs",
	"closed",
	"diffComments",
	"commitDrafts",
	"urlHistory",
] as const;

/** Set aside `id`'s state before `removeWorktree` drops it. Nothing worth keeping, nothing stored. */
export function stash(doc: Doc, id: string, now = Date.now()) {
	const worktree = doc.worktrees.find((w) => w.id === id);
	const tabs = doc.tabs.filter((t) => t.worktreeId === id);
	const worth =
		tabs.length ||
		doc.closed[id]?.length ||
		doc.diffComments[id]?.length ||
		doc.commitDrafts[id] ||
		worktree?.comment;
	if (!worktree || !worth) return;
	const kept: GoneWorktree = {
		at: now,
		worktree,
		tabs,
		groups: doc.groups.filter((g) => g.worktreeId === id),
	};
	for (const key of PER_WORKTREE) if (doc[key][id] !== undefined) kept[key] = doc[key][id] as never;
	doc.gone[id] = JSON.parse(JSON.stringify(kept)) as GoneWorktree;
	const ids = Object.keys(doc.gone);
	for (const old of ids.sort((a, b) => doc.gone[a]!.at - doc.gone[b]!.at).slice(0, -GONE_KEPT))
		delete doc.gone[old];
}

/** Put a stashed worktree back. */
export function unstash(doc: Doc, id: string) {
	const kept = doc.gone[id];
	if (!kept) return;
	delete doc.gone[id];
	if (doc.worktrees.some((w) => w.id === id)) return;
	doc.worktrees.push(kept.worktree);
	doc.tabs.push(...kept.tabs);
	doc.groups.push(...kept.groups);
	for (const key of PER_WORKTREE) if (kept[key] !== undefined) doc[key][id] = kept[key] as never;
}
