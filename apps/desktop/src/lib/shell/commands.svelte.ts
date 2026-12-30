/**
 * Shell command registry: docks, panes/tabs, spaces, palettes and the numbered chords,
 * composed with the project commands (`projectCommands.svelte.ts`) in palette order.
 */
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { IS_MAC } from "#lib/keys.ts";
import {
	EDITORS,
	IDE,
	PROJECTS,
	named,
	setSurface,
	setSurfaceKeys,
	type Command,
} from "#lib/keymap.svelte.ts";
import { surface } from "#lib/shell/surface.ts";
import { browserKey } from "#lib/stores/browser.svelte.ts";
import { focusSearch } from "#lib/search/search.svelte.ts";
import { closeActive, closeAll, closeEditors, closeOthers } from "#lib/shell/closeTab.ts";
import { activeEditor, saveActive } from "#lib/shell/editors.ts";
import { goWorktree, recentWorktrees } from "#lib/shell/navigate.ts";
import { openQuick, palettes } from "#lib/shell/palettes.svelte.ts";
import { projectCommands } from "#lib/shell/projectCommands.svelte.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { switchTab } from "#lib/shell/switcher.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { crewNav, openNthCrewmate } from "#lib/crew/workspace/navigate.svelte.ts";
import { showView } from "#lib/crew/crewViews.ts";
import { goProject } from "#lib/place/go.ts";
import {
	docks,
	toggleAllDocks,
	toggleDock,
	toggleLeftPanel,
	toggleSidebar,
} from "#lib/stores/docks.svelte.ts";
import { commitMessages, generateForSelected } from "#lib/stores/commitMessage.svelte.ts";
import { openBranchPicker } from "#lib/stores/branch.svelte.ts";
import { openDiff } from "#lib/stores/files.svelte.ts";
import { isHtml } from "#lib/stores/preview.ts";
import { previewHtml } from "#lib/stores/preview.svelte.ts";
import { hasTermView, reloadTermView } from "#lib/stores/termViews.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { stepZoom } from "#lib/stores/zoom.svelte.ts";
import { editorShellCommands } from "#lib/editor/shellCommands.ts";
import { lspCommands } from "#lib/lsp/commands.ts";
import { saveAllEditors } from "#lib/symbols.ts";
import { m } from "#lib/i18n/m.ts";

const hasWt = () => !!ws.selected;

setSurface(surface);
setSurfaceKeys(browserKey);

/** F11: the window's own full screen (the page has no title bar on Windows, so this is the only way in or out). */
async function toggleFullscreen() {
	const win = getCurrentWindow();
	await win.setFullscreen(!(await win.isFullscreen()));
}

/** Bottom dock: show it (with a terminal if empty) and focus it; hide it when focused. */
async function toggleTerminalPanel() {
	const w = ws.selected;
	if (!w) return;
	const g = ws.bottomGroup(w.id);
	if (docks.bottom && ws.focusedGroup(w.id)?.id === g.id) {
		docks.bottom = false;
		ws.focusTree(w.id);
		return;
	}
	docks.bottom = true;
	docks.zoomed = false;
	ws.focusGroup(g.id);
	if (!g.order.length) await ws.newTerminal(w.id, { groupId: g.id });
}

function dockCommands(): Command[] {
	return named([
		{
			id: "workspace::ToggleLeftDock",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_left_dock(),
			run: () => ((docks.left = !docks.left), (docks.zoomed = false)),
		},
		{
			id: "workspace::ToggleRightDock",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_right_sidebar(),
			run: () => toggleDock("right"),
		},
		{
			id: "workspace::ToggleBottomDock",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_bottom_dock(),
			run: () => {
				docks.bottom = !docks.bottom;
				docks.zoomed = false;
				if (!docks.bottom && ws.selected) ws.focusTree(ws.selected.id);
			},
		},
		{
			id: "workspace::ToggleAllDocks",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_all_docks(),
			run: toggleAllDocks,
		},
		{
			id: "workspace::ToggleZoom",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_pane_zoom(),
			run: () => (docks.zoomed = !docks.zoomed),
			when: hasWt,
		},
		{
			id: "workspace::ToggleCenteredLayout",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_centered_layout(),
			run: () => (docks.centered = !docks.centered),
		},
	]);
}

function panelCommands(): Command[] {
	return named([
		{
			id: "project_panel::ToggleFocus",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_project_panel(),
			run: () => toggleLeftPanel("explorer"),
		},
		{
			id: "git_panel::ToggleFocus",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_git_panel(),
			run: () => toggleLeftPanel("scm"),
		},
		{
			id: "terminal_panel::ToggleFocus",
			on: PROJECTS,
			label: () => m.shell_commands_toggle_terminal_panel(),
			run: () => void toggleTerminalPanel(),
			when: hasWt,
		},
	]);
}

function paletteCommands(): Command[] {
	return named([
		{
			id: "command_palette::Toggle",
			on: "anywhere",
			label: () => m.shell_commands_command_palette(),
			run: () => (palettes.commands = true),
		},
		{
			id: "atlas::Jump",
			on: "anywhere",
			label: () => m.shell_commands_jump(),
			run: () => (palettes.jump = true),
		},
		{
			id: "file_finder::Toggle",
			on: PROJECTS,
			label: () => m.shell_commands_go_to_file(),
			run: () => void openQuick(),
			when: hasWt,
		},
		{
			id: "outline::Toggle",
			on: EDITORS,
			label: () => m.shell_commands_go_to_symbol(),
			run: () => {
				const v = activeEditor();
				if (v) void import("#lib/lsp/symbolsLoad.ts").then((mod) => mod.loadSymbols(v));
				palettes.symbols = true;
			},
			when: () => !!activeEditor(),
		},
	]);
}

const hasLocalWt = () => !!ws.selected && !ws.selected.hostId;

/** A command that starts something: in the selected project on the computer `Run on` chose (`startIn.ts`). */
const starting = (start: (id: string) => unknown) => () => {
	const id = ws.selected!.id;
	void import("#lib/computers/startIn.ts").then(async ({ startIn }) => {
		const there = await startIn(id);
		if (there) await start(there);
	});
};

/** The agent tab in front, when its agent has a chat. */
function activeAgentTab() {
	const w = ws.selected;
	const tab = w && !w.hostId ? ws.tab(ws.focusedGroup(w.id)?.activeTab) : undefined;
	return tab && agents.list.some((a) => a.id === tab.agent && a.chat) && !tab.watch ? tab : undefined;
}

/** The project chat. */
function chatCommands(): Command[] {
	return named([
		{
			id: "atlas::NewAgentChat",
			on: PROJECTS,
			label: () => m.project_chat_new(),
			run: starting((id) => import("#lib/projectChat/chats.svelte.ts").then((c) => c.openNew(id))),
			when: hasLocalWt,
		},
		{
			id: "atlas::OpenLastChat",
			on: PROJECTS,
			label: () => m.project_chat_open_last(),
			run: () => void import("#lib/projectChat/chats.svelte.ts").then((c) => c.openLast(ws.selected!.id)),
			when: hasLocalWt,
		},
		{
			id: "atlas::NextWaitingChat",
			on: IDE,
			label: () => m.chat_decision_next_command(),
			run: () =>
				void import("#lib/projectChat/chats.svelte.ts").then((c) =>
					c.nextWaiting(ws.tab(ws.focusedGroup(ws.selected?.id ?? "")?.activeTab)?.conversation),
				),
		},
		{
			id: "atlas::ToggleChatTerminal",
			on: PROJECTS,
			label: () => m.project_chat_toggle(),
			// The view of the tab (the chat's header, the line above an agent terminal) asks what it must first.
			run: () =>
				window.dispatchEvent(new CustomEvent("atlas:chat-terminal", { detail: activeAgentTab()!.id })),
			when: () => !!activeAgentTab(),
		},
	]);
}

/** Tabs and panes of the selected worktree. */
function tabCommands(): Command[] {
	const split = (dir: "h" | "v") => () => {
		const g = ws.focusedGroup(ws.selected!.id);
		if (g?.activeTab) ws.split(g.id, dir, g.activeTab);
	};
	return named([
		{
			id: "workspace::NewTerminal",
			on: PROJECTS,
			label: () => m.shell_commands_new_terminal(),
			run: starting((id) => ws.newTerminal(id)),
			when: hasWt,
		},
		{
			id: "atlas::NewAgentSession",
			on: IDE,
			label: () => m.shell_commands_new_agent_session(),
			// From Agents or a project's page (their "new session" button) the session shows where it starts.
			run: () => {
				ws.view = "worktree";
				starting((id) => agents.launch(id, undefined, { ask: true }))();
			},
			when: hasWt,
		},
		{
			id: "atlas::NewBrowserTab",
			on: PROJECTS,
			label: () => m.shell_commands_new_browser_tab(),
			// The name a browser tab is stored with: an identifier that the tab label maps to the app's language.
			run: () => ws.openTab(ws.selected!.id, { kind: "browser", label: "Browser" }),
			when: hasWt,
		},
		{
			id: "atlas::PreviewHtml",
			on: PROJECTS,
			label: () => m.shell_commands_open_html_preview(),
			run: () => {
				const w = ws.selected!;
				void previewHtml(w.id, ws.focusedTab(w.id)!.path!);
			},
			when: () => {
				const w = ws.selected;
				const t = w && ws.focusedTab(w.id);
				return t?.kind === "editor" && isHtml(t.path);
			},
		},
		{
			id: "terminal::Reload",
			on: PROJECTS,
			label: () => m.shell_commands_reload_terminal(),
			run: () => {
				const tab = ws.focusedTab(ws.selected!.id)!.id;
				void reloadTermView(tab).catch((e) => toast.error(errText(e)));
			},
			when: () => !!ws.selected && hasTermView(ws.focusedTab(ws.selected.id)?.id),
		},
		{
			id: "pane::ActivateRecentItem",
			on: PROJECTS,
			label: () => m.shell_commands_switch_to_recent_tab(),
			run: () => switchTab(1),
			when: hasWt,
		},
		{
			id: "pane::ActivateOlderRecentItem",
			on: PROJECTS,
			label: () => m.shell_commands_switch_to_older_tab(),
			run: () => switchTab(-1),
			when: hasWt,
		},
		{
			id: "pane::ActivateLastItem",
			on: ["projects", "crew"],
			label: () => m.shell_commands_go_to_last_tab(),
			// With a crewmate on screen the same chord picks the last crewmate of the sidebar.
			run: () => (ws.view === "crew" ? openNthCrewmate("last") : ws.activateNth(ws.selected!.id, 9)),
			when: () => (ws.view === "crew" ? crew.sidebarOrder.length > 0 : hasWt()),
		},
		{
			id: "pane::SplitRight",
			on: PROJECTS,
			label: () => m.shell_commands_split_right(),
			run: split("h"),
			when: hasWt,
		},
		{
			id: "pane::SplitDown",
			on: PROJECTS,
			label: () => m.shell_commands_split_down(),
			run: split("v"),
			when: hasWt,
		},
		{
			id: "pane::ActivateNextItem",
			on: PROJECTS,
			label: () => m.shell_commands_next_tab(),
			run: () => ws.cycle(ws.selected!.id, 1),
			when: hasWt,
		},
		{
			id: "pane::ActivatePreviousItem",
			on: PROJECTS,
			label: () => m.shell_commands_previous_tab(),
			run: () => ws.cycle(ws.selected!.id, -1),
			when: hasWt,
		},
	]);
}

/** Closing tabs, and bringing the last one back. */
function closeCommands(): Command[] {
	return named([
		{
			id: "pane::CloseActiveItem",
			on: "anywhere",
			// Only the workbench and the loose files have tabs: elsewhere it is just "Close".
			label: () =>
				surface() === "projects" || surface() === "file"
					? m.shell_commands_close_tab()
					: m.common_action_close(),
			overModal: true,
			run: () => void closeActive(),
		},
		{
			id: "pane::CloseOtherItems",
			on: EDITORS,
			label: () => m.shell_commands_close_other_tabs(),
			run: () => void closeOthers(),
			when: () => ws.view === "file" || hasWt(),
		},
		{
			id: "pane::CloseAllItems",
			on: EDITORS,
			label: () => m.shell_commands_close_all_tabs(),
			run: () => void closeAll(),
			when: () => ws.view === "file" || hasWt(),
		},
		{
			id: "atlas::CloseEditors",
			on: PROJECTS,
			label: () => m.shell_commands_close_all_editors(),
			run: () => void closeEditors(),
			when: hasWt,
		},
		{
			id: "pane::ReopenClosedItem",
			on: PROJECTS,
			label: () => m.shell_commands_reopen_closed_tab(),
			run: () => void ws.reopenClosed(ws.selected!.id),
			when: () => !!ws.selected && !!ws.doc.closed[ws.selected.id]?.length,
		},
	]);
}

/** Git of the selected worktree. */
function gitCommands(): Command[] {
	return named([
		{
			id: "git::Diff",
			on: PROJECTS,
			label: () => m.shell_commands_open_diff(),
			run: () => openDiff(ws.selected!.id),
			when: hasWt,
		},
		{
			id: "git::GenerateCommitMessage",
			on: PROJECTS,
			label: () => m.shell_commands_generate_commit_message(),
			run: generateForSelected,
			when: () => hasWt() && commitMessages.provider.state !== "off",
		},
		{
			id: "git::Branch",
			on: PROJECTS,
			label: () => m.shell_commands_switch_branch(),
			run: () => void openBranchPicker(),
			when: hasWt,
		},
	]);
}

/** The window's views, and what is created from any of them. */
function viewCommands(): Command[] {
	return named([
		{
			id: "agent::Toggle",
			on: IDE,
			label: () => m.shell_commands_agents(),
			run: () => (ws.view = ws.view === "agents" ? "worktree" : "agents"),
		},
		// These two ids are what older versions bound to the Dashboard and to the Crew switch: a person's keys still work.
		{
			id: "atlas::Dashboard",
			on: IDE,
			label: () => m.place_command_project(),
			run: goProject,
		},
		{
			id: "atlas::ToggleCrewWorkspace",
			on: "anywhere",
			label: () => m.place_command_crew(),
			run: () => {
				if (ws.view === "crew") return goProject();
				showView("chat");
				if (!crew.selected) openNthCrewmate(1);
			},
		},
		{
			id: "atlas::ReplayCrewOnboarding",
			on: "anywhere",
			label: () => m.shell_commands_crew_replay_onboarding(),
			run: replayCrewOnboarding,
		},
		{
			id: "atlas::ToggleCrewBoard",
			on: "anywhere",
			label: () => m.shell_commands_crew_toggle_board(),
			run: () => showView(ws.view === "crew" && crewView.value === "board" ? "chat" : "board"),
			when: () => ws.view === "crew" || crew.activeCrewmates.length > 0,
		},
		{
			id: "atlas::NewWorktree",
			on: IDE,
			label: () => m.shell_commands_new_worktree(),
			run: () => (worktrees.newDialog = { open: true, repoId: null }),
		},
	]);
}

/** A crewmate's own page is offered only with its conversation on screen, under its name. */
const openMate = () =>
	ws.view === "crew" && crewView.value === "chat" && !crewNav.panel ? crew.selectedCrewmate : undefined;

function crewmateCommands(): Command[] {
	const act = (action: "profile" | "rename") => () => {
		const open = crew.selected!;
		void import("#lib/crew/workspace/actions.svelte.ts").then(({ handleContextAction }) =>
			handleContextAction(open.hostKey, open.crewmateId, action),
		);
	};
	return named([
		{
			id: "atlas::CrewmateProfile",
			on: ["crew"],
			label: () => m.place_profile_of({ name: openMate()?.name ?? "" }),
			run: act("profile"),
			when: () => !!openMate(),
		},
		{
			id: "atlas::RenameCrewmate",
			on: ["crew"],
			label: () => m.place_rename_of({ name: openMate()?.name ?? "" }),
			run: act("rename"),
			when: () => !!openMate(),
		},
		{
			id: "atlas::NewCrewGroup",
			on: "anywhere",
			label: () => m.crew_workspace_sidebar_new_group(),
			run: () => void import("#lib/crew/org/groupActions.svelte.ts").then(({ newGroup }) => newGroup()),
			// A group is kept by a server: with none that answers there is nothing to make it on.
			when: () => crew.servers.some((h) => h.key !== "" && crew.connOf(h) === "ok"),
		},
	]);
}

/** ⌘1…⌘9-style chords: spaces, tab positions and recent worktrees. */
function numberedCommands(): Command[] {
	const list: Parameters<typeof named>[0] = [];
	for (let n = 1; n <= 9; n++)
		list.push({
			id: `shell::Space${n}`,
			on: IDE,
			label: () => m.shell_commands_go_to_space({ n }),
			run: () => shell.spaceAt(n),
			when: () => !!shell.spaces[n - 1],
		});
	for (let n = 1; n <= 8; n++)
		list.push({
			id: `pane::ActivateItem${n}`,
			on: ["projects", "crew"],
			label: () => m.shell_commands_go_to_tab({ n }),
			// ⌘n: the n-th tab of the workbench, or with a crewmate on screen the n-th crewmate of the sidebar.
			run: () => (ws.view === "crew" ? openNthCrewmate(n) : ws.activateNth(ws.selected!.id, n)),
			when: () => (ws.view === "crew" ? !!crew.sidebarOrder[n - 1] : hasWt()),
		});
	for (let n = 1; n <= 6; n++)
		list.push({
			id: `atlas::RecentWorktree${n}`,
			on: IDE,
			label: () => m.shell_commands_recent_worktree({ n }),
			run: () => {
				const r = recentWorktrees()[n - 1];
				if (r) goWorktree(r.id);
			},
		});
	return named(list);
}

export function shellCommands(): Command[] {
	return [
		...named([
			{
				id: "search::Toggle",
				on: PROJECTS,
				label: () => m.shell_commands_search_in_project(),
				run: () => {
					if (!(docks.left && docks.leftPanel === "search")) toggleLeftPanel("search");
					focusSearch();
				},
				when: hasWt,
			},
			{
				id: "shell::ToggleSidebar",
				on: IDE,
				label: () => m.shell_commands_toggle_sidebar(),
				run: toggleSidebar,
			},
			// Off macOS only (their keys: lib/keys.ts); macOS has the menu's ⌘Q and the green button.
			{
				id: "shell::Quit",
				on: "anywhere",
				label: () => m.shell_commands_quit(),
				run: () => void invoke("app_quit").catch(() => {}),
				when: () => !IS_MAC,
			},
			{
				id: "shell::ToggleFullscreen",
				on: "anywhere",
				label: () => m.shell_commands_toggle_fullscreen(),
				run: toggleFullscreen,
				when: () => !IS_MAC,
			},
			{
				id: "workspace::Save",
				on: EDITORS,
				label: () => m.common_action_save(),
				run: () => void saveActive(),
			},
			{
				id: "workspace::SaveAll",
				on: EDITORS,
				label: () => m.shell_commands_save_all(),
				run: () =>
					void saveAllEditors().then((n) => {
						if (!n) toast.info(m.shell_commands_nothing_to_save());
					}),
			},
			{
				id: "shell::Back",
				on: IDE,
				label: () => m.shell_commands_go_back(),
				run: () => shell.go(-1),
				when: () => shell.canGo(-1),
			},
			{
				id: "shell::Forward",
				on: IDE,
				label: () => m.shell_commands_go_forward(),
				run: () => shell.go(1),
				when: () => shell.canGo(1),
			},
			{
				id: "shell::PreviousSpace",
				on: IDE,
				label: () => m.shell_commands_previous_space(),
				run: () => shell.cycleSpace(-1),
			},
			{
				id: "shell::NextSpace",
				on: IDE,
				label: () => m.shell_commands_next_space(),
				run: () => shell.cycleSpace(1),
			},
			{
				id: "shell::ZoomIn",
				on: "anywhere",
				label: () => m.shell_commands_zoom_in(),
				run: () => void stepZoom("in"),
			},
			{
				id: "shell::ZoomOut",
				on: "anywhere",
				label: () => m.shell_commands_zoom_out(),
				run: () => void stepZoom("out"),
			},
			{
				id: "shell::ZoomReset",
				on: "anywhere",
				label: () => m.shell_commands_zoom_reset(),
				run: () => void stepZoom("reset"),
			},
		]),
		...dockCommands(),
		...paletteCommands(),
		...panelCommands(),
		...viewCommands(),
		...crewmateCommands(),
		...tabCommands(),
		...closeCommands(),
		...gitCommands(),
		...chatCommands(),
		...projectCommands(),
		...lspCommands(),
		...editorShellCommands(),
		...numberedCommands(),
	];
}
