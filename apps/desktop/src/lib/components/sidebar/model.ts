/** Pure sidebar rules: what passes the filter, where a project sits, and the words of its worktrees. */

import { m } from "#lib/i18n/m.ts";

/** What the rules need to know about a project row. */
interface Row {
	id: string;
	name: string;
	root: string;
	branch?: string | null;
	parent?: string | null;
	pinned: boolean;
}

/** Linked worktrees of `repoId`, pinned first (stable otherwise). `sorted` is the store's order. */
export function childrenOf<P extends Row>(sorted: P[], repoId: string): P[] {
	return sorted.filter((p) => p.parent === repoId).sort((a, b) => Number(b.pinned) - Number(a.pinned));
}

/** Whether one of the texts has what was typed; all of them pass an empty filter. */
export function matches(filter: string, ...texts: (string | null | undefined)[]): boolean {
	const q = filter.trim().toLowerCase();
	return !q || texts.some((x) => !!x && x.toLowerCase().includes(q));
}

/** The parent folder's name, for a project another one shares its name with; else null. */
export function twinHint(p: Row, projects: Row[]): string | null {
	if (!projects.some((o) => o.id !== p.id && !o.parent && o.name === p.name)) return null;
	return p.root.split(/[\\/]/).at(-2) || null;
}

/** A project nobody touched for this long moves to the "Not used lately" group. */
export const UNUSED_AFTER_MS = 14 * 24 * 60 * 60 * 1000;

/**
 * Where a project sits: `gone` (its folder is not there), `unused` (not pinned, not running, not shown and
 * untouched for two weeks) or `live`. `lastActive` is the latest of the project and its worktrees.
 */
export function placeOf(
	p: { pinned: boolean; running: boolean; missing: unknown },
	lastActive: number,
	now: number,
): "live" | "unused" | "gone" {
	if (p.missing) return "gone";
	return !p.pinned && !p.running && now - lastActive > UNUSED_AFTER_MS ? "unused" : "live";
}

/**
 * The progress step of a worktree being created (`worktree://progress`, `atlas-desktop/src/worktree/create.rs`), as the
 * line under its name. A step the list does not know shows as it came.
 */
export function stepLabel(step: string): string {
	switch (step) {
		case "fetch":
			return m.sidebar_step_fetch();
		case "add":
			return m.sidebar_step_add();
		case "shared":
			return m.sidebar_step_shared();
		case "seed":
			return m.sidebar_step_seed();
		default:
			return step;
	}
}

/** `state` of a pull request as `gh pr view --json state` reports it. A state this list does not know shows lower-cased. */
function prStateWord(state: string): string {
	switch (state) {
		case "OPEN":
			return m.sidebar_worktree_row_pr_open();
		case "MERGED":
			return m.sidebar_worktree_row_pr_merged();
		case "CLOSED":
			return m.sidebar_worktree_row_pr_closed();
		default:
			return state.toLowerCase();
	}
}

/** The chip of a linked pull request: its number, and its state once the view has loaded. */
export function prChip(number: number, state: string | undefined): string {
	return state === undefined
		? m.sidebar_worktree_row_pr({ number })
		: m.sidebar_worktree_row_pr_state({ number, state: prStateWord(state) });
}
