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
	import CrewPalette from "#lib/crew/CrewPalette.svelte";
	import CrewViewBar from "#lib/crew/CrewViewBar.svelte";
	import CrewBoard from "#lib/crew/CrewBoard.svelte";
	import PauseBanner from "#lib/crew/PauseBanner.svelte";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import CrewSidebar from "#lib/crew/workspace/CrewSidebar.svelte";
	import WorkspaceEmpty from "#lib/crew/workspace/WorkspaceEmpty.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";

	// A panel (profile, recruit) covers the view it was opened over; choosing another crewmate by any path (⌘1…⌘9, a
	// strip, a card) or another view takes it away, so the thing just chosen is what shows. Only a change counts: the
	// first run of the effect must not close a panel that was opened before it.
	let shown = { selected: crew.selected, view: crewView.value };
	$effect(() => {
		const now = { selected: crew.selected, view: crewView.value };
		if (now.selected === shown.selected && now.view === shown.view) return;
		shown = now;
		untrack(() => crewNav.closePanel());
	});

	let catalogOpen = $state(false);
	let catalogDetail = $state<string | null>(null);
	// Once opened it stays mounted, so closing animates; before that its code and messages are not loaded.
	let catalogSeen = $state(false);
	$effect(() => {
		if (catalogOpen) catalogSeen = true;
	});

	// First run: no crew yet and never seen. Replays (the "?" button, the palette, Settings) set the same shared flag.
	if (
		typeof localStorage !== "undefined" &&
		!localStorage.getItem(SEEN_KEY) &&
		crew.allCrewmates.length === 0
	)
		crewOnboarding.open = true;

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

	<CrewSidebar
		hidden={crewView.value === "board"}
		onintegrations={openCatalog}
		onsettings={() => updates.show("crew")}
		onhelp={() => (crewOnboarding.open = true)}
	/>

	<!-- Top-edge view switcher (board ↔ chat): only in Crew mode -->
	<CrewViewBar />

	<!-- Right panel -->
	<div class="col-right">
		<PauseBanner />
		<Lazy load={() => import("#lib/crew/run/WorkingStrip.svelte")} props={{}} />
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
		{:else if crewView.value === "board"}
			<CrewBoard />
		{:else if crewView.value === "attention"}
			<Lazy load={() => import("#lib/crew/run/AttentionView.svelte")} props={{}} />
		{:else if crewView.value === "organization"}
			<Lazy load={() => import("#lib/crew/org/OrgView.svelte")} props={{}} />
		{:else if crew.selectedCrewmate}
			<CrewmateView />
		{:else}
			<WorkspaceEmpty />
		{/if}
	</div>

	{#if catalogSeen}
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
	{/if}
	{#if crewOnboarding.open}
		<!-- Shown once (or on a replay): its screens and messages load when it opens, not at startup. -->
		<Lazy
			load={() => import("#lib/crew/onboarding/CrewOnboarding.svelte")}
			props={{ ondone: () => (crewOnboarding.open = false) }}
		/>
	{/if}
	<CrewPalette
		bind:open={palettes.crew}
		crewmates={crew.allCrewmates.map(({ hostKey, crewmate }) => ({
			id: crewmate.id,
			hostKey,
			name: crewmate.name,
			role: crewmate.role ?? "",
			look: crewmate.look,
			state: crewmate.state,
		}))}
		onclose={() => (palettes.crew = false)}
		onSelectCrewmate={(hk, id) => void crewNav.openChat(hk, id)}
		onNewCrewmate={() => void recruit.start()}
		onIntegrations={openCatalog}
		onServerSettings={() => updates.show("crew")}
		onHelp={() => (crewOnboarding.open = true)}
	/>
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
