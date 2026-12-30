<script lang="ts">
	/**
	 * CrewWorkspace — full-window messenger layout (Discord DM style).
	 * Left column: CrewSidebar. Right panel: the Board, the selected crewmate's chat, or the empty state.
	 * Also hosts the overlays: integrations catalog, onboarding and the ⌘K palette.
	 */
	import "#lib/crew/crew.css";
	import { untrack } from "svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { palettes } from "#lib/shell/palettes.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import CrewmateView from "../../routes/(app)/CrewmateView.svelte";
	import { crewOnboarding, SEEN_KEY } from "#lib/crew/crewOnboarding.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import Contain from "#lib/errors/Contain.svelte";
	import CrewPalette from "#lib/crew/CrewPalette.svelte";
	import CrewBoard from "#lib/crew/CrewBoard.svelte";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import PauseBanner from "#lib/crew/PauseBanner.svelte";
	import HostNotice from "#lib/components/HostNotice.svelte";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import CrewSidebar from "#lib/crew/workspace/CrewSidebar.svelte";
	import WorkspaceEmpty from "#lib/crew/workspace/WorkspaceEmpty.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { newGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import { handleContextAction } from "#lib/crew/workspace/actions.svelte.ts";
	import type { PaletteCommand } from "#lib/crew/CrewPalette.svelte";
	import {
		BellRing,
		Columns3,
		FolderPlus,
		Keyboard,
		MessageSquare,
		Network,
		Pencil,
		Plug,
		Plus,
		SquarePen,
		Settings,
		Sparkles,
		UserRound,
	} from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	// A panel (profile, recruit) covers the view it was opened over; choosing another crewmate by any path (⌘1…⌘9, a
	// strip, a card) or another view takes it away, so the thing just chosen is what shows. Only a change counts: the
	// first run of the effect must not close a panel that was opened before it. A profile selects the crewmate it shows:
	// that is not another one being chosen.
	let shown = { selected: crew.selected, view: crewView.value };
	$effect(() => {
		const now = { selected: crew.selected, view: crewView.value };
		if (now.selected === shown.selected && now.view === shown.view) return;
		const sameView = now.view === shown.view;
		shown = now;
		untrack(() => {
			const panel = crewNav.panel;
			const own =
				panel?.kind === "profile" &&
				panel.hostKey === now.selected?.hostKey &&
				panel.crewmateId === now.selected.crewmateId;
			if (!(sameView && own)) crewNav.closePanel();
		});
	});

	// A deep link or a search hit of Settings that names a crew server's page (`updates.openCrewServer`): shown here.
	$effect(() => {
		const request = updates.crewServer;
		if (!request) return;
		untrack(() => {
			updates.crewServer = null;
			crewNav.openSettings(request);
		});
	});

	let newTaskOpen = $state(false);
	// Loaded when first opened, and kept so closing animates.
	let newTaskSeen = $state(false);
	$effect(() => {
		if (newTaskOpen) newTaskSeen = true;
	});
	let catalogOpen = $state(false);
	let catalogDetail = $state<string | null>(null);
	// Once opened it stays mounted, so closing animates; before that its code and messages are not loaded.
	let catalogSeen = $state(false);
	$effect(() => {
		if (catalogOpen) catalogSeen = true;
	});

	// First run: no crew yet and never seen. Decided once the servers have answered their first read: before that the
	// crew is always empty, and an existing crew would be greeted with the tour. A crew server that did not answer is
	// not "no crew" either. Replays (the "?" button, the palette, Settings) set the same shared flag.
	let firstRunChecked = false;
	$effect(() => {
		if (firstRunChecked || !crew.settled) return;
		const answered = crew.servers.every((h) => crew.connOf(h) === "ok");
		const none = crew.allCrewmates.length === 0;
		untrack(() => {
			if (!answered) return;
			firstRunChecked = true;
			// The tour sets a server up: with none, this computer hosts the crewmate and nothing has to be set up.
			const hasServer = crew.servers.some((h) => h.key !== "");
			if (typeof localStorage !== "undefined" && !localStorage.getItem(SEEN_KEY) && hasServer && none)
				crewOnboarding.open = true;
		});
	});

	// The chat of the open crewmate is in front of the person (no banner or chime for what it says), and the crewmate that
	// was open when the app last ran opens again once its server has listed it.
	$effect(() => {
		crew.chatInFront = crewView.value === "chat" && crewNav.panel === null;
		return () => (crew.chatInFront = false);
	});
	$effect(() => {
		void crew.allCrewmates.length;
		void crew.settled;
		untrack(() => void crew.restoreSelection());
	});

	// React to external signal (e.g. from CrewmateView error button).
	$effect(() => {
		if (githubCrew.openIntegrations) {
			catalogOpen = true;
			catalogDetail = "github";
			githubCrew.openIntegrations = false;
		}
	});

	function openCatalog() {
		catalogOpen = true;
		catalogDetail = null;
	}

	// The palette lists the crew in the order of ⌘1…⌘9 (the sidebar's), then the archived ones, which only it can find.
	const paletteCrewmates = $derived.by(() => {
		const byKey = new Map(crew.allCrewmates.map((e) => [e.hostKey + "\0" + e.crewmate.id, e]));
		const listed = crew.sidebarOrder.flatMap((o) => byKey.get(o.hostKey + "\0" + o.crewmateId) ?? []);
		return [...listed, ...crew.archivedCrewmates];
	});
	const paletteCommands = $derived.by((): PaletteCommand[] => {
		const open = crew.selectedCrewmate;
		const sel = crew.selected;
		const reachable = crew.servers.find((h) => isCrewServerKey(h.key) && crew.connOf(h) === "ok");
		const hasServer = crew.servers.some((h) => h.key !== "");
		const cmds: PaletteCommand[] = [
			{
				id: "new",
				name: m.crew_workspace_sidebar_header_new_crewmate(),
				icon: Plus,
				run: () => void recruit.start(),
			},
		];
		// With nobody chosen the task goes to the first mate, and the dialog says so.
		if (crew.activeCrewmates.length > 0)
			cmds.push({
				id: "new-task",
				name: m.crew_first_mate_new_task_title(),
				icon: SquarePen,
				run: () => (newTaskOpen = true),
			});
		if (reachable)
			cmds.push({
				id: "new-group",
				name: m.crew_workspace_sidebar_new_group(),
				icon: FolderPlus,
				run: () => void newGroup(),
			});
		if (open && sel) {
			cmds.push(
				{
					id: "profile",
					name: m.crew_nav_menu_profile(),
					subtitle: open.name,
					icon: UserRound,
					run: () => void handleContextAction(sel.hostKey, open.id, "profile"),
				},
				{
					id: "rename",
					name: m.common_action_rename(),
					subtitle: open.name,
					icon: Pencil,
					run: () => void handleContextAction(sel.hostKey, open.id, "rename"),
				},
			);
		}
		cmds.push(
			{
				id: "view-chat",
				name: m.crew_workspace_view_bar_chat_view(),
				icon: MessageSquare,
				run: () => showView("chat"),
			},
			{
				id: "view-board",
				name: m.crew_workspace_view_bar_board_view(),
				icon: Columns3,
				run: () => showView("board"),
			},
			{
				id: "view-attention",
				name: m.crew_chat_header_needs_you(),
				icon: BellRing,
				run: () => showView("attention"),
			},
			{
				id: "view-organization",
				name: m.crew_org_title(),
				icon: Network,
				run: () => showView("organization"),
			},
			{
				id: "integrations",
				name: m.crew_workspace_integrations_catalog_integrations(),
				icon: Plug,
				run: openCatalog,
			},
			{
				id: "settings",
				name: m.crew_workspace_sidebar_footer_crew_server_settings(),
				icon: Settings,
				// With no crew server there is no page: the app settings are where one is added.
				run: () => (hasServer ? crewNav.openSettings() : updates.show("crew")),
			},
			{
				id: "shortcuts",
				name: m.crew_workspace_palette_keyboard_shortcuts(),
				icon: Keyboard,
				run: () => updates.show("keyboard"),
			},
			{
				id: "tour",
				name: m.crew_workspace_palette_tour(),
				icon: Sparkles,
				run: () => (crewOnboarding.open = true),
			},
		);
		return cmds;
	});
</script>

<div class="crewmates-workspace">
	<!-- Cartography grid overlay -->
	<svg class="crew-grid-bg" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">
		<defs>
			<pattern id="crew-grid" width="40" height="40" patternUnits="userSpaceOnUse">
				<path d="M 40 0 L 0 0 0 40" fill="none" stroke="rgba(255,255,255,0.07)" stroke-width="0.5" />
			</pattern>
		</defs>
		<rect width="100%" height="100%" fill="url(#crew-grid)" />
	</svg>

	<Contain where="Crew sidebar" file="crew list" titlebar>
		<CrewSidebar
			onintegrations={openCatalog}
			onsettings={(hostKey) => crewNav.openSettings({ hostKey })}
			onhelp={() => (crewOnboarding.open = true)}
		/>
	</Contain>

	<!-- Right panel -->
	<div class="col-right">
		<Contain
			where="Crew view"
			file={crewNav.panel?.kind ?? crewView.value}
			identity={`${crewNav.panel?.kind ?? crewView.value}\0${crew.selected?.hostKey}\0${crew.selected?.crewmateId}`}
			close={() => {
				crewNav.closePanel();
				showView("board");
			}}
			closeLabel={m.crew_workspace_view_bar_board_view()}
		>
			<HostNotice part="crew" />
			<PauseBanner />
			{#if crewNav.panel?.kind === "profile"}
				<!-- A crewmate's profile, over whatever view is up; closing returns to it. -->
				<Lazy
					load={() => import("#lib/crew/profile/CrewmateProfile.svelte")}
					props={{
						hostKey: crewNav.panel.hostKey,
						crewmateId: crewNav.panel.crewmateId,
						focus: crewNav.panel.focus,
						onclose: () => crewNav.closePanel(),
					}}
				/>
			{:else if crewNav.panel?.kind === "recruit"}
				<Lazy
					load={() => import("#lib/crew/recruit/RecruitPanel.svelte")}
					props={{ seed: crewNav.panel, onclose: () => crewNav.closePanel() }}
				/>
			{:else if crewNav.panel?.kind === "settings"}
				<!-- One crew server's settings, a page of the workspace (the footer menu, the palette and Settings search open it). -->
				<Lazy
					load={() => import("#lib/crew/settings/serverPage/ServerSettingsPage.svelte")}
					props={{ panel: crewNav.panel }}
				/>
			{:else if crewView.value === "board"}
				<CrewBoard />
			{:else if crewView.value === "attention"}
				<Lazy load={() => import("#lib/crew/run/AttentionView.svelte")} props={{}} />
			{:else if crewView.value === "organization"}
				<Lazy load={() => import("#lib/crew/org/OrgView.svelte")} props={{}} />
			{:else if crew.selectedCrewmate}
				<CrewmateView />
			{:else}
				<ViewHeader>
					{#snippet start()}<h2>{m.crew_workspace_view_bar_chat()}</h2>{/snippet}
				</ViewHeader>
				<WorkspaceEmpty />
			{/if}
		</Contain>
	</div>

	{#if catalogSeen}
		<Contain
			where="Integrations"
			variant="overlay"
			identity={catalogOpen}
			close={() => (catalogOpen = false)}
		>
			<Lazy
				load={() => import("#lib/crew/IntegrationsCatalog.svelte")}
				props={{
					open: catalogOpen,
					detail: catalogDetail,
					onclose: () => {
						catalogOpen = false;
						catalogDetail = null;
					},
					ondetail: (id: string | null) => (catalogDetail = id),
				}}
			/>
		</Contain>
	{/if}
	{#if crewOnboarding.open}
		<Contain
			where="Crew tour"
			variant="overlay"
			identity={crewOnboarding.open}
			close={() => (crewOnboarding.open = false)}
		>
			<!-- Shown once (or on a replay): its screens and messages load when it opens, not at startup. -->
			<Lazy
				load={() => import("#lib/crew/onboarding/CrewOnboarding.svelte")}
				props={{ ondone: () => (crewOnboarding.open = false) }}
			/>
		</Contain>
	{/if}
	{#if newTaskSeen}
		<Contain where="New task" variant="overlay" identity={newTaskOpen} close={() => (newTaskOpen = false)}>
			<Lazy
				load={() => import("#lib/crew/NewTaskDialog.svelte")}
				props={{ open: newTaskOpen, onclose: () => (newTaskOpen = false) }}
			/>
		</Contain>
	{/if}
	<Contain
		where="Crew palette"
		variant="overlay"
		identity={palettes.crew}
		close={() => (palettes.crew = false)}
	>
		<CrewPalette
			bind:open={palettes.crew}
			crewmates={paletteCrewmates}
			commands={paletteCommands}
			onclose={() => (palettes.crew = false)}
			onSelectCrewmate={(hk, id) => void crewNav.openChat(hk, id)}
		/>
	</Contain>
</div>

<style>
	.crewmates-workspace {
		position: relative;
		display: flex;
		width: 100%;
		height: 100%;
		background: var(--ca-surface-base);
		overflow: hidden;
	}

	/* ─── Right panel ─────────────────────────────────────────── */
	.col-right {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}

	/* ─── Crew grid background ────────────────────────────────── */
	.crew-grid-bg {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		pointer-events: none;
		z-index: 0;
	}
	@media (prefers-color-scheme: light) {
		.crew-grid-bg path {
			stroke: rgba(0, 0, 0, 0.07);
		}
	}
</style>
