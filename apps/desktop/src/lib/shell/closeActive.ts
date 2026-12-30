/** What ⌘W and its kin (close others, all, the editors) do, by what is on screen. */
import { dismissTopLayer, toast } from "@codeatlasdev/ui";
import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { modalOpen } from "#lib/modalOpen.ts";
import { closeGroup, requestClose, requestCloseLoose } from "#lib/shell/closeTab.ts";
import { surface } from "#lib/shell/surface.ts";
import { loose } from "#lib/stores/loose.svelte.ts";
import { pinned } from "#lib/stores/tabs.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/**
 * ⌘W: closes what is on screen, from the innermost out, and never anything that is not. With nothing to close (Agents,
 * the Dashboard, the Crew's start) it does nothing; it never closes the window.
 */
export async function closeOnScreen() {
	// A menu, popover, dialog, sheet or drawer of the kit; one that refuses Escape still covers what is behind it.
	if (dismissTopLayer() || modalOpen()) return;
	// The Crew tour has no Escape of its own.
	if (crewOnboarding.open && ws.appMode === "crew") return void (crewOnboarding.open = false);
	// Sheets drawn by the app (the tour, the picture viewers) close on their own Escape.
	const sheet = [...document.querySelectorAll('[aria-modal="true"]')]
		.filter((el) => !el.closest("[hidden], [inert]"))
		.at(-1);
	if (sheet)
		return void sheet.dispatchEvent(
			new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
		);
	// The crew's store loads after the first paint: it is not pulled into the shell for this key.
	if (surface() === "crew") return (await import("#lib/crew/closeInCrew.ts")).closeInCrew();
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
