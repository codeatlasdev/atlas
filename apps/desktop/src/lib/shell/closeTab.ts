/** Every way of closing a tab or a loose file goes through here: ⌘W, the tab's ✕ and middle click, the menus. */
import { toast } from "@codeatlasdev/ui";
import { docs } from "#lib/editor/docs.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { loose } from "#lib/stores/loose.svelte.ts";
import { closable, pinned } from "#lib/stores/tabs.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** Close `ids`, asking first when that would end a program or lose edits. */
export async function requestClose(ids: string[]) {
	const open = ids.filter((id) => {
		const t = ws.tab(id);
		return !!t && !pinned(t);
	});
	const ask = open.some((id) => {
		const t = ws.tab(id)!;
		return !!docs.get(id)?.dirty || (!!t.pty && !t.watch && !(t.pty in ws.exited));
	});
	if (ask) await (await import("./closeGuard.ts")).closeAsking(open);
	else for (const id of open) ws.closeTab(id);
}

/** The same for loose files. */
export async function requestCloseLoose(paths: string[]) {
	const keys = paths.map((p) => `loose:${p}`).filter((k) => docs.get(k)?.dirty);
	if (keys.length && !(await (await import("./closeGuard.ts")).settle(keys))) return;
	for (const p of paths) loose.close(p);
}

/** Every closable tab of `groupId` but `keep`. */
export const closeGroup = (groupId: string, keep?: string) =>
	requestClose(closable(ws.group(groupId)?.order ?? [], (id) => ws.tab(id), keep));

/** ⌘W: what is on screen. Agents and the Dashboard have nothing to close. */
export async function closeActive() {
	if (ws.view === "file") return loose.active ? requestCloseLoose([loose.active]) : undefined;
	const w = ws.view === "worktree" ? ws.selected : undefined;
	if (!w) return;
	const g = ws.focusedGroup(w.id);
	const t = ws.tab(g?.activeTab);
	if (!g || !t) return;
	if (pinned(t)) {
		// The Panel stays open: tell the user once, and move on to a neighbour.
		toast.info(m.shell_commands_panel_stays_open());
		const next = g.order.find((id) => !pinned(ws.tab(id)));
		if (next) ws.activate(next);
		return;
	}
	await requestClose([t.id]);
}

export async function closeOthers() {
	if (ws.view === "file") return requestCloseLoose(loose.files.filter((f) => f !== loose.active));
	const g = ws.view === "worktree" ? ws.focusedGroup(ws.selected!.id) : undefined;
	if (g) await closeGroup(g.id, g.activeTab ?? undefined);
}

export async function closeAll() {
	if (ws.view === "file") return requestCloseLoose([...loose.files]);
	if (ws.view === "worktree") await closeGroup(ws.openGroup(ws.selected!.id).id);
}

export async function closeEditors() {
	if (ws.view !== "worktree") return;
	await requestClose(
		ws
			.tabsOf(ws.selected!.id)
			.filter((t) => t.kind === "editor")
			.map((t) => t.id),
	);
}
