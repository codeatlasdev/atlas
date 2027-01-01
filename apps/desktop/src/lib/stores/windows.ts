/**
 * One window of tabs per project: the tabs of all its copies (the main checkout and its worktrees) share the panes,
 * the layout and the history kept under the main checkout's id. A tab's own `worktreeId` only says where it runs.
 * A document saved when each worktree had a window of its own is joined as it is loaded
 * (`crates/atlas-core/src/state/workspace.rs`).
 */
import { leaves, removeLeaf } from "#lib/stores/layout.ts";
import { pinned } from "#lib/stores/tabs.ts";
import type { Doc, Tab } from "#lib/stores/workspaceTypes.ts";

/** What a window keeps besides its panes and tabs. */
const PER_WINDOW = ["layouts", "focusedGroup", "bottomGroup", "recentTabs", "closed"] as const;

/** The window a worktree's tabs are in, named by the project's main checkout. */
export const homeOf = (doc: Pick<Doc, "worktrees">, worktreeId: string): string =>
	doc.worktrees.find((w) => w.id === worktreeId)?.repoId || worktreeId;

/** Every tab of a window, wherever it runs. */
export function windowTabs(doc: Doc, home: string): Tab[] {
	const copies = new Set(doc.worktrees.filter((w) => (w.repoId || w.id) === home).map((w) => w.id));
	copies.add(home);
	return doc.tabs.filter((t) => copies.has(t.worktreeId));
}

/** Tabs with no pane of the window go to the end of its first one, made when there is none. */
export function placeLoose(doc: Doc, home: string) {
	const panes = new Map(doc.groups.filter((g) => g.worktreeId === home).map((g) => [g.id, g]));
	const loose = windowTabs(doc, home).filter((t) => !panes.get(t.groupId)?.order.includes(t.id));
	if (!loose.length) return;
	const layout = doc.layouts[home];
	let first = layout && panes.get(leaves(layout)[0]!);
	if (!first) {
		doc.groups.push({ id: crypto.randomUUID(), worktreeId: home, activeTab: null, order: [] });
		first = doc.groups.at(-1)!;
		doc.layouts[home] = { type: "leaf", group: first.id };
		doc.focusedGroup[home] = first.id;
	}
	for (const t of loose) {
		t.groupId = first.id;
		if (!first.order.includes(t.id)) first.order.push(t.id);
	}
	first.activeTab ??= first.order[0] ?? null;
}

/** As the app opens: a window with nothing but its Panel starts on the message box, which is no tab in front. */
export function restToAsk(doc: Doc) {
	const used = new Set(doc.tabs.filter((t) => !pinned(t)).map((t) => homeOf(doc, t.worktreeId)));
	for (const g of doc.groups) if (!used.has(g.worktreeId)) g.activeTab = null;
}

/** Drop a pane with no tab. The last one of a window and the bottom dock's stay. */
export function dropIfEmpty(doc: Doc, groupId: string) {
	const g = doc.groups.find((x) => x.id === groupId);
	if (!g || g.order.length || doc.bottomGroup[g.worktreeId] === groupId) return;
	const layout = doc.layouts[g.worktreeId];
	if (!layout || leaves(layout).length <= 1) return;
	const rest = removeLeaf(layout, groupId)!;
	doc.layouts[g.worktreeId] = rest;
	doc.groups = doc.groups.filter((x) => x.id !== groupId);
	if (doc.focusedGroup[g.worktreeId] === groupId) doc.focusedGroup[g.worktreeId] = leaves(rest)[0]!;
}

/** Take tabs out of a window, with the panes they were alone in. */
export function unplace(doc: Doc, home: string, ids: Set<string>) {
	const touched = doc.groups.filter((g) => g.worktreeId === home && g.order.some((id) => ids.has(id)));
	for (const g of touched) {
		const at = g.order.indexOf(g.activeTab ?? "");
		g.order = g.order.filter((id) => !ids.has(id));
		if (!g.activeTab || !ids.has(g.activeTab)) continue;
		const next = g.order[Math.max(0, Math.min(at, g.order.length - 1))];
		g.activeTab = next && !pinned(doc.tabs.find((t) => t.id === next)) ? next : null;
	}
	for (const g of touched) dropIfEmpty(doc, g.id);
	const recent = doc.recentTabs[home];
	if (recent) doc.recentTabs[home] = recent.filter((id) => !ids.has(id));
}

/** Forget a window no copy uses any more. */
export function sweepWindow(doc: Doc, home: string) {
	if (doc.worktrees.some((w) => (w.repoId || w.id) === home)) return;
	doc.groups = doc.groups.filter((g) => g.worktreeId !== home);
	for (const key of PER_WINDOW) delete doc[key][home];
}

/** A copy changed project (its main checkout was added, or left): what is open in it goes to the window it is in now. */
export function rehome(doc: Doc, worktreeId: string, from: string) {
	const to = homeOf(doc, worktreeId);
	if (to === from) return;
	const closed = (doc.closed[from] ?? []).map((c) => ({ ...c, worktreeId: c.worktreeId ?? from }));
	const alone = !doc.worktrees.some((w) => w.id !== worktreeId && homeOf(doc, w.id) === from);
	if (alone && !doc.layouts[to]) {
		// The window itself moves: its splits and what was in front stay.
		for (const key of ["layouts", "focusedGroup", "bottomGroup", "recentTabs"] as const) {
			if (doc[key][from] !== undefined) doc[key][to] = doc[key][from] as never;
			delete doc[key][from];
		}
		for (const g of doc.groups) if (g.worktreeId === from) g.worktreeId = to;
		if (closed.length) doc.closed[to] = [...closed, ...(doc.closed[to] ?? [])];
		delete doc.closed[from];
		return;
	}
	const ids = new Set(doc.tabs.filter((t) => t.worktreeId === worktreeId).map((t) => t.id));
	const recent = (doc.recentTabs[from] ?? []).filter((id) => ids.has(id));
	unplace(doc, from, ids);
	placeLoose(doc, to);
	if (recent.length) doc.recentTabs[to] = [...recent, ...(doc.recentTabs[to] ?? [])];
	const mine = closed.filter((c) => c.worktreeId === worktreeId);
	if (mine.length) {
		doc.closed[to] = [...mine, ...(doc.closed[to] ?? [])];
		doc.closed[from] = doc.closed[from]!.filter((c) => (c.worktreeId ?? from) !== worktreeId);
	}
	sweepWindow(doc, from);
}
