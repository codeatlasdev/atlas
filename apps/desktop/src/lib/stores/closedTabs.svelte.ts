/** Tabs that are closed and can come back: reopened (⌘⇧T), or terminals that were kept running without a tab. */
import { host } from "#lib/host.ts";
import { firstMovable, pinned } from "#lib/stores/tabs.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
import type { TabKind } from "#lib/stores/workspaceTypes.ts";

/** Reopen the most recently closed tab of the project, in the copy it ran in. Terminals restart in their cwd. */
export async function reopenClosed(worktreeId: string): Promise<Tab | undefined> {
	const stack = ws.closedIn(worktreeId);
	const c = stack[stack.length - 1];
	if (!c) return;
	const home = ws.home(worktreeId);
	ws.doc.closed[home] = stack.slice(0, -1);
	const at = ws.worktree(c.worktreeId) ? c.worktreeId! : home;
	const groupId = ws.openGroup(worktreeId).id;
	let t: Tab | undefined;
	if (c.kind === "terminal") {
		const { argv, env, label, agent, cwd } = c;
		t = await ws.newTerminal(at, { argv, env, label, agent, groupId, cwd });
	} else {
		const { index: _index, worktreeId: _at, ...rest } = c;
		t = ws.openTab(at, { ...rest, kind: rest.kind as TabKind }, groupId);
	}
	const g = ws.group(groupId);
	if (t && g && c.index >= 0) {
		const place = Math.max(
			firstMovable(g.order, (id) => ws.tab(id)),
			Math.min(c.index, g.order.length - 1),
		);
		g.order = g.order.filter((x) => x !== t.id);
		g.order.splice(place, 0, t.id);
	}
	return t;
}

/**
 * Close a terminal's tab and leave its program running: the sidebar keeps its row, and opens the same one again.
 * `false`: there is no program of its own to keep.
 */
export function detach(tabId: string): boolean {
	const t = ws.tab(tabId);
	if (!t?.pty || t.watch || pinned(t) || t.pty in ws.exited) return false;
	const kept = $state.snapshot(t) as Tab;
	const home = ws.home(t.worktreeId);
	const closed = ws.doc.closed[home];
	ws.closeTab(tabId, false);
	// Not something to reopen with ⌘⇧T: that would start a second program.
	if (closed) ws.doc.closed[home] = closed;
	else delete ws.doc.closed[home];
	ws.doc.detached.push(kept);
	return true;
}

/** Open a kept terminal again, as it was. */
export function reattach(tabId: string): Tab | undefined {
	const i = ws.doc.detached.findIndex((t) => t.id === tabId);
	const kept = ws.doc.detached[i];
	if (!kept || !ws.worktree(kept.worktreeId)) return;
	ws.doc.detached.splice(i, 1);
	const g = ws.openGroup(kept.worktreeId);
	ws.doc.tabs.push({ ...kept, groupId: g.id });
	g.order.push(tabId);
	ws.activate(tabId);
	return ws.tab(tabId);
}

/** End a kept terminal's program and forget its row. */
export function endDetached(tabId: string) {
	const kept = ws.doc.detached.find((t) => t.id === tabId);
	if (!kept) return;
	ws.doc.detached = ws.doc.detached.filter((t) => t.id !== tabId);
	if (!kept.pty) return;
	ws.forgetPty(kept.pty);
	void host.ptyKill(kept.pty).catch(() => {});
}
