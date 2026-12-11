<script lang="ts">
	/**
	 * CrewSidebar — the Crew workspace's left column: header, the first mate (hero), the crewmate list grouped by crew
	 * server and project, crew-server failure rows and the footer. It also publishes the on-screen order for ⌘1…⌘9.
	 */
	import { flip } from "svelte/animate";
	import { Pause, Pencil, Play, Settings2, Users } from "@lucide/svelte";
	import { crewServerLabel, isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { shortcutOrder } from "#lib/crew/crewmateOrder.ts";
	import {
		favoriteOf,
		loadFavorites,
		saveFavorites,
		visibleSections,
		withFavorite,
	} from "#lib/crew/sidebar.ts";
	import { layout, visibleGroups, type CrewGroup } from "#lib/crew/groups.ts";
	import { upperFirst } from "#lib/i18n/fmt.ts";
	import {
		handleContextAction,
		handleGroupAction,
		handleGroupProjects,
	} from "#lib/crew/workspace/actions.svelte.ts";
	import CrewmateListRow from "#lib/crew/CrewmateListRow.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import HeroFavorite from "#lib/crew/workspace/HeroFavorite.svelte";
	import SidebarHeader from "#lib/crew/workspace/SidebarHeader.svelte";
	import SidebarFooter from "#lib/crew/workspace/SidebarFooter.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		hidden = false,
		onintegrations,
		onsettings,
		onhelp,
	}: { hidden?: boolean; onintegrations: () => void; onsettings: () => void; onhelp: () => void } = $props();

	let favMap = $state(loadFavorites());

	const favoriteEntry = $derived(favoriteOf(favMap, crew.allCrewmates));
	const nonFavCrewmates = $derived(
		favoriteEntry
			? crew.allCrewmates.filter(
					(x) => !(x.hostKey === favoriteEntry.hostKey && x.crewmate.id === favoriteEntry.crewmate.id),
				)
			: crew.allCrewmates,
	);
	// Crew groups (#804) first, each naming its server; the crewmates of no group stay under their server. A server
	// that never made a group lists exactly as before.
	const laidOut = $derived(
		layout(
			crew.allCrewmates,
			crew.servers,
			(hostKey) =>
				crew.servers.find((h) => h.key === hostKey)?.name ?? upperFirst(m.common_os_your_computer()),
		),
	);
	const sections = $derived(laidOut.sections);
	const listed = $derived(visibleSections(sections, nonFavCrewmates));
	const listedGroups = $derived(visibleGroups(laidOut.groups, nonFavCrewmates));

	// ⌘1…⌘9 follow what is on screen: the first mate, then the list (commands.svelte.ts reads it from the store).
	$effect(() => {
		crew.sidebarOrder = shortcutOrder(favoriteEntry, sections, laidOut.groups);
	});

	// The group whose instructions, secrets and defaults are being edited (#805).
	// A group's teams and mission (#698): opened from its header, resolved from the store when shown.
	let teamsOpen = $state(false);
	let teamsFor = $state<{ hostKey: string; groupId: string } | null>(null);
	const teamsGroup = $derived(
		teamsFor
			? crew.servers.find((h) => h.key === teamsFor!.hostKey)?.groups?.find((g) => g.id === teamsFor!.groupId)
			: undefined,
	);
	function editTeams(hostKey: string, groupId: string) {
		teamsFor = { hostKey, groupId };
		teamsOpen = true;
	}
	let configOpen = $state(false);
	let configFor = $state<{ hostKey: string; group: CrewGroup } | null>(null);
	function editGroup(hostKey: string, id: string) {
		const group = crew.servers.find((h) => h.key === hostKey)?.groups?.find((g) => g.id === id);
		if (!group) return;
		configFor = { hostKey, group };
		configOpen = true;
	}

	function setFavorite(hostKey: string, crewmateId: string) {
		favMap = withFavorite(favMap, hostKey, crewmateId);
		saveFavorites(favMap);
	}

	function select(hostKey: string, crewmateId: string) {
		void crew.select(hostKey, crewmateId);
	}

	function isActive(hostKey: string, crewmateId: string): boolean {
		return crew.selected?.hostKey === hostKey && crew.selected?.crewmateId === crewmateId;
	}
</script>

<!-- Hidden (not removed: scroll and list state survive) while the Board is up: it covers every crewmate,
     so picking one there meant nothing. -->
<div class="col-left" {hidden}>
	<SidebarHeader />

	{#if favoriteEntry}
		<HeroFavorite
			hero={favoriteEntry}
			active={isActive(favoriteEntry.hostKey, favoriteEntry.crewmate.id)}
			onselect={() => select(favoriteEntry.hostKey, favoriteEntry.crewmate.id)}
		/>
	{/if}

	<!-- Crewmate list (non-favorite). With no crewmates the footer "Add a crew server" is the CTA; with only the hero
	     there is nothing more to list. -->
	<div class="crewmate-list" role="list">
		{#each crew.servers.filter((h) => !h.ok && isCrewServerKey(h.key)) as h (h.key)}
			<!-- A crew server that didn't answer: say so instead of an empty list that looks like the crew is gone. -->
			<div class="empty-state" role="status">
				<p class="empty-sub">
					{h.error
						? m.crew_workspace_sidebar_cant_reach_error({ server: crewServerLabel(h.name), error: h.error })
						: m.crew_workspace_sidebar_cant_reach({ server: crewServerLabel(h.name) })}
				</p>
				<button class="text-link" onclick={() => void crew.retryFailed()}>{m.common_action_retry()}</button>
			</div>
		{/each}
		{#each listedGroups as g (g.hostKey + g.id)}
			<div class="host-hd group-hd" data-status={g.status}>
				<span class="group-name">{g.name}</span>
				{#if g.status === "paused"}
					<span class="status-tag">{m.crew_status_paused()}</span>
				{/if}
				<span class="group-server">{g.hostName}</span>
				<button
					class="group-act group-edit"
					title={m.crew_workspace_sidebar_group_projects({ name: g.name })}
					aria-label={m.crew_workspace_sidebar_group_projects({ name: g.name })}
					onclick={() => void handleGroupProjects(g.hostKey, g.id, g.name)}
				>
					<Pencil size={12} />
				</button>
				{#if crew.groupConfigOf(g.hostKey)}
					<button
						class="group-act"
						title={m.crew_group_config_open({ name: g.name })}
						aria-label={m.crew_group_config_open({ name: g.name })}
						onclick={() => editGroup(g.hostKey, g.id)}
					>
						<Settings2 size={12} />
					</button>
				{/if}
				{#if crew.orgCapOf(g.hostKey)}
					<button
						class="group-act"
						title={m.crew_org_teams_open({ name: g.name })}
						aria-label={m.crew_org_teams_open({ name: g.name })}
						onclick={() => editTeams(g.hostKey, g.id)}
					>
						<Users size={12} />
					</button>
				{/if}
				{#each crew.groupActionsOf(g.hostKey, g.id) as act (act)}
					<button
						class="group-act"
						title={act === "pause"
							? m.crew_workspace_sidebar_group_pause({ name: g.name })
							: m.crew_workspace_sidebar_group_resume({ name: g.name })}
						aria-label={act === "pause"
							? m.crew_workspace_sidebar_group_pause({ name: g.name })
							: m.crew_workspace_sidebar_group_resume({ name: g.name })}
						onclick={() => void handleGroupAction(g.hostKey, g.id, act)}
					>
						{#if act === "pause"}<Pause size={12} />{:else}<Play size={12} />{/if}
					</button>
				{/each}
			</div>
			{#if g.empty}
				<p class="empty-sub group-empty">{m.crew_workspace_sidebar_group_empty()}</p>
			{/if}
			{#each g.crewmates as { hostKey, crewmate } (crewmate.id)}
				<div animate:flip={{ duration: 200 }}>
					<CrewmateListRow
						{crewmate}
						active={isActive(hostKey, crewmate.id)}
						unread={crew.hasUnread(hostKey, crewmate.id)}
						isFavorite={favoriteEntry?.hostKey === hostKey && favoriteEntry?.crewmate.id === crewmate.id}
						onclick={() => select(hostKey, crewmate.id)}
						onFavorite={() => setFavorite(hostKey, crewmate.id)}
						onContextAction={(action) => handleContextAction(hostKey, crewmate.id, action)}
					/>
				</div>
			{/each}
		{/each}
		{#each listed as section (section.hostKey)}
			{#if sections.length > 1 || laidOut.groups.length > 0}
				<div class="host-hd">{section.hostName}</div>
			{/if}
			{#each section.projects as pg (pg.projectName ?? "__none__")}
				{#if pg.projectName}
					<div class="project-hd"><span>{pg.projectName}</span></div>
				{/if}
				{#each pg.crewmates as { hostKey, crewmate } (crewmate.id)}
					<div animate:flip={{ duration: 200 }}>
						<CrewmateListRow
							{crewmate}
							active={isActive(hostKey, crewmate.id)}
							unread={crew.hasUnread(hostKey, crewmate.id)}
							isFavorite={favoriteEntry?.hostKey === hostKey && favoriteEntry?.crewmate.id === crewmate.id}
							onclick={() => select(hostKey, crewmate.id)}
							onFavorite={() => setFavorite(hostKey, crewmate.id)}
							status={crew.statusOf(hostKey, crewmate)}
							statusActions={crew.statusActionsOf(hostKey, crewmate)}
							onContextAction={(action) => handleContextAction(hostKey, crewmate.id, action)}
						/>
					</div>
				{/each}
			{/each}
		{/each}
	</div>

	<SidebarFooter {onintegrations} {onsettings} {onhelp} />
</div>

{#if teamsGroup && teamsFor}
	<Lazy
		load={() => import("#lib/crew/org/TeamsDialog.svelte")}
		props={{
			get open() {
				return teamsOpen;
			},
			set open(v: boolean) {
				teamsOpen = v;
			},
			get hostKey() {
				return teamsFor?.hostKey ?? "";
			},
			get group() {
				return teamsGroup as CrewGroup;
			},
		}}
	/>
{/if}

{#if configFor}
	<!-- Its code loads the first time a group's settings open: the startup bundle does not carry it. -->
	<Lazy
		load={() => import("#lib/crew/workspace/GroupConfigDialog.svelte")}
		props={{
			get open() {
				return configOpen;
			},
			set open(v: boolean) {
				configOpen = v;
			},
			get hostKey() {
				return configFor?.hostKey ?? "";
			},
			get group() {
				return configFor?.group as CrewGroup;
			},
		}}
	/>
{/if}

<style>
	.col-left[hidden] {
		display: none;
	}
	.col-left {
		width: 270px;
		flex: none;
		display: flex;
		flex-direction: column;
		background: var(--ca-surface-sunken);
		border-right: 0.5px solid var(--ca-outline-subtle);
	}

	/* Host header (multi-host only) */
	.host-hd {
		font-size: 10.5px;
		font-weight: 600;
		letter-spacing: 0.06em;
		color: var(--ca-text-secondary);
		padding: 10px 12px 2px;
	}

	/* A crew group (#804): its name, and the crew server it lives on as a property of the group. */
	.group-hd {
		display: flex;
		align-items: baseline;
		justify-content: space-between;
		gap: 8px;
		text-transform: none;
	}
	.group-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--ca-text-primary);
	}
	.group-server {
		flex: none;
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 400;
	}
	/* A paused group: the same tag a paused crewmate wears. */
	.status-tag {
		flex: none;
		font-size: 10px;
		font-weight: 500;
		letter-spacing: 0;
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 14%, transparent);
		border-radius: 10px;
		padding: 1px 6px;
		white-space: nowrap;
	}
	.group-act {
		flex: none;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 20px;
		height: 20px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.group-act:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.group-empty {
		padding: 2px 12px 6px;
	}

	/* Project sub-header within a host section */
	.project-hd {
		font-size: 10.5px;
		font-weight: 600;
		letter-spacing: 0.05em;
		color: var(--ca-text-secondary);
		padding: 8px 12px 2px;
		text-transform: uppercase;
	}

	/* Crewmate list */
	.crewmate-list {
		flex: 1;
		overflow-y: auto;
	}

	/* Empty states */
	.empty-state {
		display: flex;
		flex-direction: column;
		align-items: center;
		padding: 32px 16px;
		gap: 6px;
		text-align: center;
	}

	.empty-sub {
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin: 0;
		line-height: 1.5;
	}
</style>
