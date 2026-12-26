<script lang="ts">
	/**
	 * CrewSidebar — the Crew workspace's left column: header, the first mate (hero), the crewmate list grouped by crew
	 * server and project, crew-server failure rows and the footer. It also publishes the on-screen order for ⌘1…⌘9.
	 */
	import { untrack } from "svelte";
	import { flip } from "svelte/animate";
	import { ChevronRight, Ellipsis, Pause, Play, Plus, Settings2, Users } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import { crew, type Crewmate } from "#lib/stores/crew.svelte.ts";
	import { shortcutOrder } from "#lib/crew/crewmateOrder.ts";
	import { visibleSections } from "#lib/crew/sidebar.ts";
	import { layout, visibleGroups, type CrewGroup } from "#lib/crew/groups.ts";
	import { palettes } from "#lib/shell/palettes.svelte.ts";
	import { upperFirst } from "#lib/i18n/fmt.ts";
	import { handleGroupAction, recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
	import CrewmateListRow from "#lib/crew/CrewmateListRow.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import HeroFavorite from "#lib/crew/workspace/HeroFavorite.svelte";
	import CrewPulse from "#lib/crew/workspace/CrewPulse.svelte";
	import CrewDeck from "#lib/crew/workspace/CrewDeck.svelte";
	import ServerStatus from "#lib/crew/workspace/ServerStatus.svelte";
	import { DECK_MIN, deckRoom } from "#lib/crew/workspace/deck.ts";
	import { FACE_PAD } from "#lib/crew/crewmateFace.ts";
	import SidebarHeader from "#lib/crew/workspace/SidebarHeader.svelte";
	import SidebarFooter from "#lib/crew/workspace/SidebarFooter.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		hidden = false,
		onintegrations,
		onsettings,
		onhelp,
	}: {
		hidden?: boolean;
		onintegrations: () => void;
		onsettings: (hostKey: string) => void;
		onhelp: () => void;
	} = $props();

	const favoriteEntry = $derived(firstMate.hero);
	// Archived crewmates are kept out of the list, the deck, the first mate and ⌘1…⌘9: they wait in their own section.
	const active = $derived(crew.activeCrewmates);
	const archived = $derived(crew.archivedCrewmates);
	let archivedOpen = $state(false);
	/** Nobody on the crew: the invitation is the whole list, so it stands in the middle of it, not over a hole. */
	const alone = $derived(active.length === 0 && archived.length === 0);
	const nonFavCrewmates = $derived(
		favoriteEntry
			? active.filter(
					(x) => !(x.hostKey === favoriteEntry.hostKey && x.crewmate.id === favoriteEntry.crewmate.id),
				)
			: active,
	);
	// Crew groups (#804) first, each naming its server; the crewmates of no group stay under their server. A server
	// that never made a group lists exactly as before.
	const laidOut = $derived(
		layout(
			active,
			crew.servers,
			(hostKey) =>
				crew.servers.find((h) => h.key === hostKey)?.name ?? upperFirst(m.common_os_your_computer()),
		),
	);
	const sections = $derived(laidOut.sections);
	const listed = $derived(visibleSections(sections, nonFavCrewmates));
	const listedGroups = $derived(visibleGroups(laidOut.groups, nonFavCrewmates));
	// Rows glide only when the list reorders. When one leaves or arrives, what follows the rows (the invitation, the
	// "Archived" header) jumps to its place, so the rows jump with it instead of sliding under it.
	let glide = 200;
	let rowsBefore = -1;
	$effect.pre(() => {
		const rows = nonFavCrewmates.length;
		glide = rows === rowsBefore ? 200 : 0;
		rowsBefore = rows;
	});
	const slide = () => ({ duration: glide });

	// A server that keeps the first mate takes over the pin this computer had for it.
	$effect(() => {
		for (const h of crew.servers) void [h.ok, h.firstMateCap, h.crewmates];
		untrack(() => void firstMate.adopt());
	});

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

	/** Every way into a crewmate (a row, the first mate) shows its chat, whatever view was up. */
	function open(hostKey: string, crewmateId: string) {
		void crewNav.openChat(hostKey, crewmateId);
	}

	function isActive(hostKey: string, crewmateId: string): boolean {
		return crew.selected?.hostKey === hostKey && crew.selected?.crewmateId === crewmateId;
	}

	// The deck stands at the foot of the list only when the rows leave room for it: measured on the rows alone (the
	// deck would change the scroll height it is judged by), and again whenever the column or the rows change size.
	let list = $state<HTMLElement>();
	let body = $state<HTMLElement>();
	let room = $state(false);
	// Below the deck's size the crew is the first mate alone (or nobody): invite the next one where the rows would be, as
	// long as a crew server answers (one that does not has its can't-reach row instead).
	const invite = $derived(
		active.length < DECK_MIN && crew.servers.some((h) => crew.connOf(h) === "ok" && isCrewServerKey(h.key)),
	);
	$effect(() => {
		if (!list || !body) return;
		const measure = () => (room = deckRoom(list!.clientHeight, body!.offsetHeight, active.length));
		const ro = new ResizeObserver(measure);
		ro.observe(list);
		ro.observe(body);
		measure();
		return () => ro.disconnect();
	});
</script>

<!-- One row for the grouped and the ungrouped lists: they drifted apart when each had its own copy (a paused crewmate in a
     group lost its status and its menu actions). -->
{#snippet crewmateRow(hostKey: string, crewmate: Crewmate)}
	<CrewmateListRow
		{hostKey}
		{crewmate}
		active={isActive(hostKey, crewmate.id)}
		unread={crew.hasUnread(hostKey, crewmate.id)}
		onclick={() => open(hostKey, crewmate.id)}
	/>
{/snippet}

<!-- Hidden (not removed: scroll and list state survive) while the Board is up: it covers every crewmate,
     so picking one there meant nothing. -->
<div class="col-left" {hidden} style:--face-pad={FACE_PAD}>
	<SidebarHeader />

	{#if favoriteEntry}
		<HeroFavorite
			hero={favoriteEntry}
			active={isActive(favoriteEntry.hostKey, favoriteEntry.crewmate.id)}
			onselect={() => open(favoriteEntry.hostKey, favoriteEntry.crewmate.id)}
		/>
	{/if}

	<CrewPulse />

	<!-- Crewmate list (non-favorite). With no crew server the footer "Add a crew server" is the CTA; with nobody or only
	     the hero, the list invites the next one. The deck is the last thing in the scroll area, pushed to its foot. -->
	<div class="crewmate-list" role="list" bind:this={list}>
		<div class="list-body" class:alone bind:this={body}>
			{#each crew.servers.filter((h) => crew.connOf(h) !== "ok" && isCrewServerKey(h.key)) as h (h.key)}
				<!-- A crew server that is not answering yet: its state in words (connecting, or why it can't be reached and
				     when it is tried again), never an empty list that looks like the crew is gone. -->
				<ServerStatus server={h} />
			{/each}
			{#each listedGroups as g (g.hostKey + g.id)}
				<div class="host-hd group-hd" data-status={g.status}>
					<span class="group-name">{g.name}</span>
					{#if g.status === "paused"}
						<span class="status-tag">{m.crew_status_paused()}</span>
					{/if}
					<span class="group-server">{g.hostName}</span>
					<!-- The group's actions live in one "…" menu, shown on hover and focus: four icons on every header were noise. -->
					{#if crew.groupActionsOf(g.hostKey, g.id).length > 0 || crew.groupConfigOf(g.hostKey) || crew.orgCapOf(g.hostKey)}
						<DropdownMenu align="end">
							{#snippet triggerChild(props)}
								<button
									{...props}
									class="group-act group-more"
									aria-label={m.crew_workspace_sidebar_group_more({ name: g.name })}
								>
									<Ellipsis size={14} aria-hidden="true" />
								</button>
							{/snippet}
							{#each crew.groupActionsOf(g.hostKey, g.id) as act (act)}
								<DropdownMenuItem onclick={() => void handleGroupAction(g.hostKey, g.id, act, g.name)}>
									{#snippet icon()}{#if act === "pause"}<Pause size={14} />{:else}<Play
												size={14}
											/>{/if}{/snippet}
									{act === "pause"
										? m.crew_workspace_sidebar_group_pause({ name: g.name })
										: m.crew_workspace_sidebar_group_resume({ name: g.name })}
								</DropdownMenuItem>
							{/each}
							{#if crew.groupConfigOf(g.hostKey)}
								<DropdownMenuItem onclick={() => editGroup(g.hostKey, g.id)}>
									{#snippet icon()}<Settings2 size={14} />{/snippet}
									{m.crew_group_config_open({ name: g.name })}
								</DropdownMenuItem>
							{/if}
							{#if crew.orgCapOf(g.hostKey)}
								<DropdownMenuItem onclick={() => editTeams(g.hostKey, g.id)}>
									{#snippet icon()}<Users size={14} />{/snippet}
									{m.crew_org_teams_open({ name: g.name })}
								</DropdownMenuItem>
							{/if}
						</DropdownMenu>
					{/if}
				</div>
				{#if g.empty}
					<p class="empty-sub group-empty">{m.crew_workspace_sidebar_group_empty()}</p>
				{/if}
				{#each g.crewmates as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
					<div animate:flip={slide()}>{@render crewmateRow(hostKey, crewmate)}</div>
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
					{#each pg.crewmates as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
						<div animate:flip={slide()}>{@render crewmateRow(hostKey, crewmate)}</div>
					{/each}
				{/each}
			{/each}
			{#if invite}
				<!-- A crew of one (the first mate alone): the list says what comes next instead of standing empty. -->
				<button class="invite" onclick={() => recruit.start()} disabled={recruit.creating}>
					<span class="invite-face" aria-hidden="true"><Plus size={14} /></span>
					<span class="invite-body">
						<span class="invite-title">{m.crew_workspace_empty_recruit_a_crewmate()}</span>
						<span class="invite-sub">{m.crew_workspace_sidebar_invite_sub()}</span>
					</span>
				</button>
			{/if}
			{#if archived.length > 0}
				<!-- Archived crewmates, collapsed: out of the list and the shortcuts, one click from restoring. -->
				<button
					class="archived-hd"
					aria-expanded={archivedOpen}
					onclick={() => (archivedOpen = !archivedOpen)}
				>
					<ChevronRight size={12} class={archivedOpen ? "chev open" : "chev"} aria-hidden="true" />
					<span>{m.crew_workspace_sidebar_archived({ count: archived.length })}</span>
				</button>
				{#if archivedOpen}
					{#each archived as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
						{@render crewmateRow(hostKey, crewmate)}
					{/each}
				{/if}
			{/if}
		</div>
		{#if room}
			<div class="deck-slot"><CrewDeck onmore={() => (palettes.crew = true)} /></div>
		{/if}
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
		width: var(--crew-sidebar-w, 270px);
		flex: none;
		display: flex;
		flex-direction: column;
		background: var(--ca-surface-sunken);
		border-right: 0.5px solid var(--ca-outline-subtle);
		/* One gutter for the whole column: the left and right edge of every piece of content (section headers, the
		   first mate, the pulse, the faces, the times and the menus). A full-width hit area (a row, the card) is
		   inset by --side-hit and pads the rest, so its content still lands on the gutter. */
		--side-gutter: 16px;
		--side-hit: 6px;
	}

	/* Host header (multi-host only) */
	.host-hd {
		font-size: 10.5px;
		font-weight: 600;
		letter-spacing: 0.06em;
		color: var(--ca-text-secondary);
		padding: 10px var(--side-gutter) 2px;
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
	.group-act:hover,
	.group-act[aria-expanded="true"] {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	/* Out of sight until the header is pointed at or one of its controls has focus. */
	.group-more {
		opacity: 0;
	}
	.group-hd:hover .group-more,
	.group-hd:focus-within .group-more,
	.group-more[aria-expanded="true"] {
		opacity: 1;
	}
	.archived-hd {
		display: flex;
		align-items: center;
		gap: 4px;
		width: 100%;
		padding: 10px var(--side-gutter) 4px;
		border: none;
		background: none;
		font: inherit;
		font-size: 10.5px;
		font-weight: 600;
		letter-spacing: 0.06em;
		color: var(--ca-text-secondary);
		cursor: default;
		text-align: left;
	}
	.archived-hd:hover {
		color: var(--ca-text-primary);
	}
	.archived-hd :global(.chev) {
		transition: transform 120ms ease;
	}
	.archived-hd :global(.chev.open) {
		transform: rotate(90deg);
	}
	.group-empty {
		padding: 2px var(--side-gutter) 6px;
	}

	/* Project sub-header within a host section */
	.project-hd {
		font-size: 10.5px;
		font-weight: 600;
		letter-spacing: 0.05em;
		color: var(--ca-text-secondary);
		padding: 8px var(--side-gutter) 2px;
		text-transform: uppercase;
	}

	/* Crewmate list */
	.crewmate-list {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		display: flex;
		flex-direction: column;
	}
	.list-body {
		flex: none;
	}
	.list-body.alone {
		flex: 1;
		display: flex;
		flex-direction: column;
	}
	.list-body.alone .invite {
		flex-direction: column;
		margin-block: auto;
		text-align: center;
		text-wrap: balance;
	}
	.deck-slot {
		flex: none;
		margin-top: auto;
	}

	/* The invitation to a second crewmate: a row in the list's geometry, its face a dashed outline still to fill. */
	.invite {
		display: flex;
		align-items: center;
		gap: 10px;
		width: calc(100% - 2 * var(--side-hit));
		margin: 4px var(--side-hit) 0;
		padding: 10px calc(var(--side-gutter) - var(--side-hit));
		border: none;
		border-radius: 10px;
		background: none;
		text-align: left;
		color: var(--ca-text-secondary);
		cursor: default;
		transition: background 0.15s ease;
	}
	.invite:hover {
		background: var(--ca-vibrancy-fill);
	}
	.invite:hover .invite-face {
		border-color: var(--ca-accent);
		color: var(--ca-accent);
		transform: rotate(90deg);
	}
	.invite-face {
		flex: none;
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
		border: 1.5px dashed currentColor;
		border-radius: 50%;
		transition:
			transform 0.3s cubic-bezier(0.34, 1.56, 0.64, 1),
			border-color 0.15s ease,
			color 0.15s ease;
	}
	.invite-body {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.invite-title {
		font-size: 14px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.invite-sub {
		font-size: 12px;
		line-height: 1.4;
	}
	@media (prefers-reduced-motion: reduce) {
		.invite:hover .invite-face {
			transform: none;
		}
	}

	/* Empty states */
	.empty-sub {
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin: 0;
		line-height: 1.5;
	}
</style>
