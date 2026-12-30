/** Pure sidebar rules: which worktrees pass the filter, child ordering, strongest agent state, row labels. */

import { m } from "#lib/i18n/m.ts";
import type { AgentState } from "#lib/stores/agents.svelte.ts";

/** What the rules need to know about a project row. */
interface Row {
	id: string;
	name: string;
	root: string;
	branch?: string | null;
	parent?: string | null;
	pinned: boolean;
}

/** Worktree facts the filter looks at. */
interface Wt {
	name: string;
	archived: boolean;
}

/** Linked worktrees of `repoId`, pinned first (stable otherwise). `sorted` is the store's order. */
export function childrenOf<P extends Row>(sorted: P[], repoId: string): P[] {
	return sorted.filter((p) => p.parent === repoId).sort((a, b) => Number(b.pinned) - Number(a.pinned));
}

/** Does the row survive the filter text and the "show archived" toggle? */
export function matches(p: Row, w: Wt | undefined, filter: string, showArchived: boolean): boolean {
	if (w?.archived && !showArchived) return false;
	const q = filter.trim().toLowerCase();
	return !q || [p.name, p.branch ?? "", w?.name ?? "", p.root].some((x) => x.toLowerCase().includes(q));
}

/** Below this many, a line that stands for the others saves nothing. */
const FOLD_FROM = 4;

/** The rows somebody uses, and the others: with sixty worktrees, a list of all of them hides the three that matter. */
export function foldUnused<P>(rows: P[], used: (row: P) => boolean): { shown: P[]; folded: P[] } {
	const folded = rows.filter((r) => !used(r));
	return folded.length < FOLD_FROM ? { shown: rows, folded: [] } : { shown: rows.filter(used), folded };
}

/** The parent folder's name, for a project another one shares its name with; else null. */
export function twinHint(p: Row, projects: Row[]): string | null {
	if (!projects.some((o) => o.id !== p.id && !o.parent && o.name === p.name)) return null;
	return p.root.split(/[\\/]/).at(-2) || null;
}

/** A branch that only repeats the row's name (`user/fix-login` on `fix-login`) says nothing. */
export function branchHint(branch: string | null | undefined, label: string): string | null {
	return branch && branch !== label && !branch.endsWith(`/${label}`) ? branch : null;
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

const GLYPH_ORDER: AgentState[] = ["blocked", "waiting", "working", "done", "idle"];

/** Strongest agent state among a set of states, or null when there are none. */
export function strongest(states: AgentState[]): AgentState | null {
	return GLYPH_ORDER.find((s) => states.includes(s)) ?? null;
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
