<script lang="ts">
	/**
	 * CrewList: the crewmates that no project of this computer holds (the ones in a project are listed under it): the
	 * first mate, the crew groups, the rest by server and project, and the archived ones. A crew server that does not
	 * answer is named here, whether the section is open or not. With `server`, the list of the server the person is in:
	 * everybody who lives there, always open.
	 */
	import { untrack } from "svelte";
	import { flip } from "svelte/animate";
	import { Plus } from "@lucide/svelte";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import { crew, type Crewmate } from "#lib/stores/crew.svelte.ts";
	import { shortcutOrder } from "#lib/crew/crewmateOrder.ts";
	import { visibleSections } from "#lib/crew/sidebar.ts";
	import { layout, visibleGroups } from "#lib/crew/groups.ts";
	import { upperFirst } from "#lib/i18n/fmt.ts";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
	import CrewmateListRow from "#lib/crew/CrewmateListRow.svelte";
	import HeroFavorite from "#lib/crew/workspace/HeroFavorite.svelte";
	import ServerStatus from "#lib/crew/workspace/ServerStatus.svelte";
	import { FACE_PAD } from "#lib/crew/crewmateFace.ts";
	import SideSection from "#lib/shell/side/SideSection.svelte";
	import { heldBy } from "#lib/shell/side/held.ts";
	import { insideOf } from "#lib/shell/side/inside.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import FolderRow from "#lib/folders/FolderRow.svelte";
	import GroupMenu from "#lib/place/GroupMenu.svelte";
	import { publishOrder } from "#lib/place/order.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import "#lib/shell/side/side.css";

	let {
		filter = "",
		skip = new Set<string>(),
		open: startOpen = false,
		server,
	}: {
		/** The one crew server listed: its key. */
		server?: string;
		filter?: string;
		/** `crewmateKey`s listed elsewhere. */
		skip?: Set<string>;
		/** Open from the start: there is nothing else to show. */
		open?: boolean;
	} = $props();

	let toggled = $state<boolean>();
	const needle = $derived(filter.trim().toLocaleLowerCase());
	const matches = ({ crewmate }: { crewmate: Crewmate }) =>
		!needle ||
		[crewmate.name, crewmate.role, crewmate.project?.url ?? ""].some((t) =>
			t?.toLocaleLowerCase().includes(needle),
		);
	// Archived crewmates are kept out of the list, the first mate and ⌘1…⌘9: they wait in their own section.
	const listedHere = (e: { hostKey: string; crewmate: Crewmate }) =>
		(server === undefined || e.hostKey === server) && !skip.has(crewmateKey(e.hostKey, e.crewmate.id));
	const favoriteEntry = $derived(firstMate.hero && listedHere(firstMate.hero) ? firstMate.hero : undefined);
	const servers = $derived(
		server === undefined ? crew.servers : crew.servers.filter((h) => h.key === server),
	);
	const active = $derived(crew.activeCrewmates.filter(listedHere));
	const archived = $derived(
		crew.archivedCrewmates.filter((e) => server === undefined || e.hostKey === server),
	);
	let archivedOpen = $state(false);
	/** A server's folders a person closed here; a filter opens them. */
	let closedGroups = $state<Record<string, boolean>>({});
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
	const found = $derived(nonFavCrewmates.filter(matches));
	const listed = $derived(visibleSections(sections, found));
	const listedGroups = $derived(
		visibleGroups(laidOut.groups, found).filter((g) => !needle || g.crewmates.length > 0),
	);
	const hero = $derived(favoriteEntry && matches(favoriteEntry) ? favoriteEntry : undefined);
	const listedArchived = $derived(archived.filter(matches));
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

	// ⌘1…⌘9 follow what is on screen: the open project's crewmates, the first mate, then the list.
	$effect(() => {
		const order = shortcutOrder(favoriteEntry ?? null, sections, laidOut.groups);
		untrack(() => publishOrder("rest", order));
	});

	const others = $derived(active.length + archived.length);
	/** Closed until asked: these take no part in the projects here. A filter or the page of one of them opens it. */
	const shownHere = $derived(
		ws.view === "crew" &&
			!!crew.selected &&
			!skip.has(crewmateKey(crew.selected.hostKey, crew.selected.crewmateId)),
	);
	/** Every way into a crewmate (a row, the first mate) shows its chat, whatever view was up. */
	function open(hostKey: string, crewmateId: string) {
		void crewNav.openChat(hostKey, crewmateId);
	}

	/** One thing is on at a time: the crewmate whose page is up. */
	const chatUp = $derived(ws.view === "crew" && crewView.value === "chat" && crewNav.panel === null);

	function isActive(hostKey: string, crewmateId: string): boolean {
		return chatUp && crew.selected?.hostKey === hostKey && crew.selected?.crewmateId === crewmateId;
	}

	// The crew is the first mate alone (or nobody): invite the next one where the rows would be (not under an empty title
	// when that one is listed in its project, whose + has it), as long as a crew server answers (one that does not has its can't-reach row instead).
	const invite = $derived(
		!needle &&
			!skip.size &&
			(server === undefined ? crew.activeCrewmates.length < 2 : active.length === 0) &&
			servers.some((h) => crew.connOf(h) === "ok" && (isCrewServerKey(h.key) || h.crewmates.length > 0)),
	);

	const held = (list: { hostKey: string; crewmate: Crewmate }[]) =>
		heldBy(list.map((e) => insideOf.crewmate(e.hostKey, e.crewmate, isActive)));

	/** A server with nobody on it has one thing to say (the invitation): it is not folded away. */
	const expanded = $derived(
		server !== undefined || (toggled ?? (startOpen || !!needle || shownHere || (others === 0 && invite))),
	);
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

<div class="crew-list" style:--face-pad={FACE_PAD}>
	{#each servers.filter((h) => crew.connOf(h) !== "ok" && isCrewServerKey(h.key)) as h (h.key)}
		<!-- A crew server that is not answering yet: its state in words (connecting, or why it can't be reached and
		     when it is tried again), never an empty list that looks like the crew is gone. -->
		<ServerStatus server={h} />
	{/each}
	{#if server !== undefined}
		<div class="side-title side-head own">
			<span>{m.place_group_crewmates()}</span>
			<button
				class="add"
				aria-label={m.crew_workspace_sidebar_header_new_crewmate()}
				title={m.crew_workspace_sidebar_header_new_crewmate()}
				onclick={() => recruit.start({ hostKey: server })}
			>
				<Plus size={14} />
			</button>
		</div>
	{:else if others > 0 || listedGroups.length > 0 || invite}
		<div class="section">
			<SideSection
				label={m.place_other_crewmates()}
				count={others}
				open={expanded}
				held={expanded ? undefined : held([...active, ...archived])}
				ontoggle={() => (toggled = !expanded)}
			/>
		</div>
	{/if}
	{#if expanded}
		<div role="list">
			{#if hero}
				<HeroFavorite
					{hero}
					active={isActive(hero.hostKey, hero.crewmate.id)}
					onselect={() => open(hero.hostKey, hero.crewmate.id)}
				/>
			{/if}
			{#each listedGroups as g (g.hostKey + g.id)}
				{@const open = !closedGroups[g.hostKey + g.id] || !!needle}
				<!-- A crew server's group is a folder of its crewmates: the same row as a project's folder. -->
				<div class="server-folder" data-status={g.status}>
					<FolderRow
						name={g.name}
						{open}
						count={g.crewmates.length}
						held={open ? undefined : held(g.crewmates)}
						ontoggle={() => (closedGroups[g.hostKey + g.id] = open)}
					>
						{#snippet aside()}
							{#if g.status === "paused"}
								<span class="status-tag">{m.crew_status_paused()}</span>
							{/if}
							<span class="group-server">{g.hostName}</span>
						{/snippet}
						{#snippet menu()}<GroupMenu hostKey={g.hostKey} id={g.id} name={g.name} />{/snippet}
					</FolderRow>
				</div>
				{#if open}
					{#if g.empty}
						<p class="empty-sub group-empty">{m.crew_workspace_sidebar_group_empty()}</p>
					{/if}
					{#each g.crewmates as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
						<div animate:flip={slide()}>{@render crewmateRow(hostKey, crewmate)}</div>
					{/each}
				{/if}
			{/each}
			{#each listed as section (section.hostKey)}
				{#if sections.length > 1 || laidOut.groups.length > 0}
					<div class="side-title host-hd">{section.hostName}</div>
				{/if}
				{#each section.projects as pg (pg.projectName ?? "__none__")}
					{#if pg.projectName}
						<div class="side-title project-hd"><span>{pg.projectName}</span></div>
					{/if}
					{#each pg.crewmates as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
						<div animate:flip={slide()}>{@render crewmateRow(hostKey, crewmate)}</div>
					{/each}
				{/each}
			{/each}
			{#if invite}
				<!-- A crew of one (the first mate alone): the list says what comes next instead of standing empty. -->
				<button class="invite" onclick={() => recruit.start({ hostKey: server })} disabled={recruit.creating}>
					<span class="invite-face" aria-hidden="true"><Plus size={14} /></span>
					<span class="invite-body">
						<span class="invite-title">{m.crew_workspace_empty_recruit_a_crewmate()}</span>
						<span class="invite-sub">{m.crew_workspace_sidebar_invite_sub()}</span>
					</span>
				</button>
			{/if}
			{#if listedArchived.length > 0}
				<!-- Archived crewmates, collapsed: out of the list and the shortcuts, one click from restoring. -->
				<div class="archived-hd">
					<SideSection
						label={m.crew_workspace_sidebar_archived({ count: listedArchived.length })}
						open={archivedOpen || !!needle}
						held={archivedOpen || needle ? undefined : held(listedArchived)}
						ontoggle={() => (archivedOpen = !archivedOpen)}
					/>
				</div>
				{#if archivedOpen || needle}
					{#each listedArchived as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
						{@render crewmateRow(hostKey, crewmate)}
					{/each}
				{/if}
			{/if}
			{#if needle && !hero && found.length === 0 && listedArchived.length === 0}
				<p class="empty-sub no-match">{m.crew_workspace_sidebar_no_match({ filter: filter.trim() })}</p>
			{/if}
		</div>
	{/if}
</div>

<style>
	.crew-list {
		flex: none;
		display: flex;
		flex-direction: column;
		margin: 0 -10px;
		/* The list's gutter is the sidebar's: rows are inset by --side-hit and pad the rest. */
		--side-gutter: 18px;
		--side-hit: 10px;
	}
	.section {
		padding: 0 var(--side-hit);
	}
	.own {
		margin-inline: var(--side-hit);
		padding-left: 8px;
	}
	.add {
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	/* Host header (multi-host only) */
	.host-hd {
		padding: 10px var(--side-gutter) 2px;
		margin-top: 4px;
	}

	.server-folder {
		padding: 4px var(--side-hit) 0 0;
	}
	.server-folder :global(.group-more) {
		opacity: 0;
	}
	.server-folder:hover :global(.group-more),
	.server-folder:focus-within :global(.group-more),
	.server-folder :global(.group-more[aria-expanded="true"]) {
		opacity: 1;
	}
	.group-server {
		flex: none;
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 11px;
		color: var(--ca-text-secondary);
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
	.archived-hd {
		padding: 0 var(--side-hit);
	}
	.group-empty {
		padding: 2px var(--side-gutter) 6px;
	}

	/* Project sub-header within a host section */
	.project-hd {
		padding: 10px var(--side-gutter) 4px;
	}

	.no-match {
		padding: 12px var(--side-gutter);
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
		border-color: var(--ca-brand-main);
		color: var(--ca-brand-main);
		transform: rotate(90deg);
	}
	.invite-face {
		flex: none;
		display: grid;
		place-items: center;
		width: 32px;
		height: 28px;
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
