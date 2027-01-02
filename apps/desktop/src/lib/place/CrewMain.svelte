<script lang="ts">
	/**
	 * CrewMain: what the main column shows of a crewmate or of the crew: the crewmate's page (its conversation), the
	 * Board, the Organization, and over them a profile, the recruit flow or one server's settings.
	 */
	import "#lib/crew/crew.css";
	import { untrack } from "svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import CrewmateView from "../../routes/(app)/CrewmateView.svelte";
	import { crewOnboarding, SEEN_KEY } from "#lib/crew/crewOnboarding.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import Contain from "#lib/errors/Contain.svelte";
	import CrewBoard from "#lib/crew/CrewBoard.svelte";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import PauseBanner from "#lib/crew/PauseBanner.svelte";
	import HostNotice from "#lib/components/HostNotice.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import WorkspaceEmpty from "#lib/crew/workspace/WorkspaceEmpty.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { place } from "#lib/place/place.svelte.ts";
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
			if (!(sameView && own)) crewNav.dropPanel();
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
			// Somebody who is already making or setting something up is not walked through it first.
			if (crewNav.panel || crewOnboarding.open || crewOnboarding.flow || crewOnboarding.draft.server) return;
			// The tour sets a server up: with none, this computer hosts the crewmate and nothing has to be set up.
			const hasServer = crew.servers.some((h) => h.key !== "");
			if (typeof localStorage !== "undefined" && !localStorage.getItem(SEEN_KEY) && hasServer && none)
				crewOnboarding.openAt("intro");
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
		// Not while the person has a panel open: the crewmate coming back would read as one chosen and close it.
		if (crewNav.panel) return;
		untrack(() => void crew.restoreSelection());
	});

	// React to external signal (e.g. from CrewmateView error button).
	$effect(() => {
		if (githubCrew.openIntegrations) {
			place.catalog = { detail: "github" };
			githubCrew.openIntegrations = false;
		}
	});
</script>

<div class="crew-main">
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
		{:else if crewView.value === "organization"}
			<Lazy load={() => import("#lib/crew/org/OrgView.svelte")} props={{}} />
		{:else if crew.selectedCrewmate}
			<CrewmateView />
		{:else}
			<ViewHeader>
				{#snippet start()}
					<ShowSidebar />
					<h2>{m.crew_workspace_view_bar_chat()}</h2>
				{/snippet}
			</ViewHeader>
			<WorkspaceEmpty />
		{/if}
	</Contain>
</div>

<style>
	.crew-main {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
		min-height: 0;
	}
</style>
