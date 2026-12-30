/** Every way of closing a tab or a loose file goes through here: ⌘W, the tab's ✕ and middle click, the menus. */
import { docs } from "#lib/editor/docs.svelte.ts";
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

/** The keys and menu items that close by what is on screen: their rules load with the first use, not with the shell. */
const byScreen = () => import("./closeActive.ts");
export const closeActive = async () => (await byScreen()).closeOnScreen();
export const closeOthers = async () => (await byScreen()).closeOthers();
export const closeAll = async () => (await byScreen()).closeAll();
export const closeEditors = async () => (await byScreen()).closeEditors();
