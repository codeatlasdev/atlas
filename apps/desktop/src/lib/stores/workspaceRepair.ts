/**
 * What a saved workspace must hold so no screen throws on it, applied to the document as it is loaded. `docShapeError`
 * decides whether the file is a workspace at all; this mends one that is (a hand edit, a crash mid-change, an old bug)
 * and never drops a tab:
 * - two worktrees or groups with one id are one (later fields win, a group's tabs are the union);
 * - an identical tab listed twice is one; a different tab under a taken id gets `id~2`;
 * - every tab is in exactly one group of its worktree, in that group's `order`, once;
 * - a layout keeps only well-formed nodes, each group once; a group with tabs that lost its place gives them to the
 *   first pane, and a layout with nothing left is removed (it is created again on selection).
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { leaves } from "#lib/stores/layout.ts";
import type { Doc, Layout, Tab, TabGroup } from "#lib/stores/workspaceTypes.ts";

const list = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x) => typeof x === "string") : []);

function uniqueTabs(tabs: Tab[]): Tab[] {
	const seen = new Map<string, string>();
	return tabs.flatMap((t) => {
		const json = JSON.stringify(t);
		let id = t.id;
		for (let n = 2; seen.has(id); n++) {
			if (seen.get(id) === JSON.stringify({ ...t, id })) return [];
			id = `${t.id}~${n}`;
		}
		seen.set(id, id === t.id ? json : JSON.stringify({ ...t, id }));
		return [id === t.id ? t : { ...t, id }];
	});
}

/** The well-formed part of a layout node; `used` collects the groups placed so far. */
function mend(
	node: unknown,
	groups: ReadonlyMap<string, TabGroup>,
	worktreeId: string,
	used: Set<string>,
): Layout | null {
	const n = node as {
		type?: unknown;
		group?: unknown;
		dir?: unknown;
		ratio?: unknown;
		first?: unknown;
		second?: unknown;
	};
	if (n?.type === "leaf") {
		const id = n.group;
		if (typeof id !== "string" || used.has(id) || groups.get(id)?.worktreeId !== worktreeId) return null;
		used.add(id);
		return n as Layout;
	}
	if (n?.type !== "split") return null;
	const first = mend(n.first, groups, worktreeId, used);
	const second = mend(n.second, groups, worktreeId, used);
	if (!first || !second) return first ?? second;
	const dir = n.dir === "v" ? "v" : "h";
	const ratio = typeof n.ratio === "number" ? n.ratio : 0.5;
	if (first === n.first && second === n.second && dir === n.dir && ratio === n.ratio) return n as Layout;
	return { type: "split", dir, first, second, ratio };
}

/** `doc` mended in place (before it becomes the store's state). */
export function repairDoc(doc: Doc): Doc {
	doc.worktrees = dedupeBy(
		doc.worktrees,
		(w) => w.id,
		(a, b) => ({ ...a, ...b }),
	);
	doc.groups = dedupeBy(
		doc.groups,
		(g) => g.id,
		(a, b) => ({ ...a, ...b, order: [...list(a.order), ...list(b.order)] }),
	);
	doc.tabs = uniqueTabs(doc.tabs);
	doc.recentWorktrees = dedupeBy(doc.recentWorktrees);
	for (const record of [doc.recentTabs, doc.urlHistory])
		for (const [k, v] of Object.entries(record)) record[k] = dedupeBy(v);
	for (const [k, v] of Object.entries(doc.diffComments)) doc.diffComments[k] = dedupeBy(v, (c) => c.id);

	const groups = new Map(doc.groups.map((g) => [g.id, g]));
	const placed = new Set<string>();
	for (const [worktreeId, node] of Object.entries(doc.layouts)) {
		const layout = mend(node, groups, worktreeId, placed);
		if (layout) doc.layouts[worktreeId] = layout;
		else delete doc.layouts[worktreeId];
	}
	for (const id of Object.values(doc.bottomGroup)) if (groups.has(id)) placed.add(id);

	// Where each tab goes: its own group when that one is on screen, else the worktree's first pane.
	const home = new Map<string, TabGroup>();
	for (const t of doc.tabs) {
		let g = groups.get(t.groupId);
		if (!g || g.worktreeId !== t.worktreeId || !placed.has(g.id)) {
			const layout = doc.layouts[t.worktreeId];
			if (layout) g = groups.get(leaves(layout)[0]);
			else {
				// No pane at all: its own group (or any of the worktree's) becomes the only one.
				if (!g || g.worktreeId !== t.worktreeId) g = doc.groups.find((x) => x.worktreeId === t.worktreeId);
				if (!g) {
					g = { id: `${t.worktreeId}~group`, worktreeId: t.worktreeId, activeTab: null, order: [] };
					doc.groups.push(g);
					groups.set(g.id, g);
				}
				doc.layouts[t.worktreeId] = { type: "leaf", group: g.id };
				placed.add(g.id);
			}
			t.groupId = g!.id;
		}
		home.set(t.id, g!);
	}
	for (const g of doc.groups) {
		const order = dedupeBy(list(g.order).filter((id) => home.get(id) === g));
		const known = new Set(order);
		for (const t of doc.tabs) if (home.get(t.id) === g && !known.has(t.id)) order.push(t.id);
		if (!Array.isArray(g.order) || order.join("\0") !== g.order.join("\0")) g.order = order;
		if (!g.activeTab || home.get(g.activeTab) !== g) {
			const active = order[0] ?? null;
			if (g.activeTab !== active) g.activeTab = active;
		}
	}
	return doc;
}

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
