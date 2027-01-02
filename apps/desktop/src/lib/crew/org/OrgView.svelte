<!--
	The organization in one view (#698, Scenario H): every group, its teams, the crewmates in them placed by who they
	report to, what each is doing now and the delegations in flight. A visualization, never the model: it joins what hostd
	said (`crew/orgGraph.ts`, tested against the real payloads). Two renderings of the same data: the graph, and a list
	(the outline a screen reader and the keyboard get; the arrow keys of the graph follow the edges).
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Pencil } from "@lucide/svelte";
	import { Button, DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { newGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import PlaceTitle from "#lib/crew/PlaceTitle.svelte";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import { presenceLabel } from "#lib/crew/status/presence.ts";
	import {
		buildOrg,
		CARD,
		edgePath,
		geometry,
		neighbour,
		outlineOf,
		type Direction,
		type OrgColumn,
		type OrgNode,
	} from "#lib/crew/orgGraph.ts";
	import { m } from "#lib/i18n/m.ts";
	import { orgMode } from "./orgMode.svelte.ts";
	import TeamsDialog from "./TeamsDialog.svelte";

	// The board's tasks name what each card is doing and which delegations are in flight; the board's loader fills them
	// (every visit reads them again), and the attention list says who needs a person.
	onMount(() => {
		crew.boardOpen = true;
		void crew.loadBoardTasks();
		void crew.loadAttention();
		return () => {
			crew.boardOpen = false;
		};
	});

	const hostName = (key: string) => crew.servers.find((s) => s.key === key)?.name ?? key;
	/** The servers and crewmates of the place this view is about (`crewNav.scope`). */
	const servers = $derived(crew.servers.filter((s) => crewNav.inScope(s.key)));
	const view = $derived(
		buildOrg(
			crew.allCrewmates.filter((b) => crewNav.inScope(b.hostKey, b.crewmate.id)),
			servers.map((s) => ({ key: s.key, name: s.name, groups: s.groups })),
			hostName,
			crew.boardTasks,
		),
	);
	const geo = $derived(geometry(view));
	const nodes = $derived(view.lanes.flatMap((l) => l.columns.flatMap((c) => c.nodes)));
	const byKey = $derived(new Map(nodes.map((n) => [n.key, n])));
	const orgServers = $derived(servers.filter((s) => s.orgCap));
	/** No server has a group: the owner is told how to get teams instead of looking at one lane of unplaced cards. */
	const needsGroup = $derived(
		orgServers.length > 0 && orgServers.every((s) => (s.groups ?? []).length === 0),
	);
	const olderServer = $derived(servers.some((s) => s.ok && !s.orgCap));

	function open(n: OrgNode) {
		void crewNav.openChat(n.hostKey, n.id);
	}

	/** The crewmate of a card, for its presence. */
	const crewmateOf = (n: OrgNode) =>
		crew.allCrewmates.find((b) => b.hostKey === n.hostKey && b.crewmate.id === n.id)?.crewmate;
	/** The presence in the words of the sidebar and the board (offline, failed, queued...), never a vocabulary of its own. */
	const presenceOf = (n: OrgNode) => {
		const c = crewmateOf(n);
		return c ? crewPresence(n.hostKey, c) : undefined;
	};
	const stateText = (n: OrgNode): string => {
		const p = presenceOf(n);
		return p ? presenceLabel(p.presence, p.step) : m.crew_org_state_idle();
	};
	/** Needs you as the attention list says it (the strip, the view and the board agree); a server without it keeps the old rule. */
	const needs = (n: OrgNode): boolean =>
		crew.attention[n.hostKey] !== undefined
			? crew.attention[n.hostKey]!.entries.some((e) => e.crewmateId === n.id && e.ready !== 0)
			: n.needsYou;

	function laneTitle(l: { name: string | null; hostName: string }): string {
		return l.name === null
			? m.crew_org_lane_default({ server: l.hostName })
			: m.crew_org_lane_group({ name: l.name, server: l.hostName });
	}

	function policyText(c: OrgColumn): string {
		const p = c.policy;
		if (!p) return "";
		if (p.error) return m.crew_org_team_policy_error();
		if (p.rules === 0 && !p.budget) return m.crew_org_team_policy_none();
		return p.budget
			? m.crew_org_team_rules_budget({ count: p.rules })
			: m.crew_org_team_rules({ count: p.rules });
	}

	let root = $state<HTMLElement>();
	const ids = $derived(new Map(nodes.map((n, i) => [n.key, i])));

	/** Arrow keys follow the edges: up to the manager, down to a report, left and right along the row. */
	function onKey(e: KeyboardEvent, n: OrgNode) {
		const dir = (
			{ ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right" } as Record<
				string,
				Direction
			>
		)[e.key];
		if (!dir) return;
		const to = neighbour(view, n.key, dir);
		if (to === undefined) return;
		e.preventDefault();
		root?.querySelector<HTMLElement>(`[data-org="${ids.get(to)}"]`)?.focus();
	}

	/** The work a card hands to others now, for the list. */
	const handedTo = (n: OrgNode) =>
		view.edges
			.filter((e) => e.kind === "delegation" && e.from === n.key)
			.map((e) => ({ to: byKey.get(e.to), label: e.label }))
			.filter((d): d is { to: OrgNode; label: string | undefined } => d.to !== undefined);

	let teamsFor = $state<{ hostKey: string; groupId: string; teamId?: string } | undefined>();
	let teamsOpen = $state(false);
	/** The teams dialog of a group; with `teamId`, at that team (its section open, the cursor in its name). */
	function editTeams(hostKey: string, groupId: string | null, teamId?: string) {
		if (groupId === null || !crew.orgCapOf(hostKey)) return;
		teamsFor = { hostKey, groupId, teamId };
		teamsOpen = true;
	}
	const teamsGroup = $derived(
		teamsFor
			? crew.servers.find((s) => s.key === teamsFor!.hostKey)?.groups?.find((g) => g.id === teamsFor!.groupId)
			: undefined,
	);
</script>

<section class="org" aria-labelledby="org-title" bind:this={root}>
	<ViewHeader place={crewNav.scopeName()}>
		{#snippet start()}<PlaceTitle><h2 id="org-title">{m.crew_org_title()}</h2></PlaceTitle>{/snippet}
		{#snippet end()}
			<div class="modes" role="group" aria-label={m.crew_org_mode_aria()}>
				<button
					class:active={orgMode.value === "graph"}
					aria-pressed={orgMode.value === "graph"}
					onclick={() => (orgMode.value = "graph")}
				>
					{m.crew_org_mode_graph()}
				</button>
				<button
					class:active={orgMode.value === "list"}
					aria-pressed={orgMode.value === "list"}
					onclick={() => (orgMode.value = "list")}
				>
					{m.crew_org_mode_list()}
				</button>
			</div>
		{/snippet}
	</ViewHeader>

	{#if orgServers.length > 0}
		<div class="note-row">
			{#if needsGroup}<p class="note">{m.crew_org_needs_group()}</p>{/if}
			{#if orgServers.length === 1}
				<Button
					size="sm"
					variant={needsGroup ? "filled" : "ghost"}
					onclick={() => void newGroup(orgServers[0].key)}
				>
					{m.crew_org_group_new_title()}
				</Button>
			{:else}
				<DropdownMenu align="start">
					{#snippet triggerChild(props)}
						<Button {...props} size="sm" variant={needsGroup ? "filled" : "ghost"}>
							{m.crew_org_group_new_title()}
						</Button>
					{/snippet}
					{#each orgServers as s (s.key)}
						<DropdownMenuItem onclick={() => void newGroup(s.key)}>{s.name}</DropdownMenuItem>
					{/each}
				</DropdownMenu>
			{/if}
		</div>
	{/if}
	{#if olderServer}
		<p class="note">{m.crew_org_older_server()}</p>
	{/if}

	{#if view.lanes.length === 0}
		<div class="note-row">
			<p class="empty">{m.crew_org_empty()}</p>
			<Button size="sm" onclick={() => void recruit.start()}>
				{m.crew_workspace_empty_recruit_a_crewmate()}
			</Button>
		</div>
	{:else if orgMode.value === "graph"}
		<div class="scroll">
			<div
				class="canvas"
				style:width="{geo.width}px"
				style:height="{geo.height}px"
				style:--l-name="{CARD.lines[0]}px"
				style:--l-role="{CARD.lines[1]}px"
				style:--l-state="{CARD.lines[2]}px"
				style:--l-work="{CARD.lines[3]}px"
			>
				<svg class="edges" width={geo.width} height={geo.height} aria-hidden="true">
					{#each view.edges as e, i (i)}
						{@const a = geo.cards.get(e.from)}
						{@const b = geo.cards.get(e.to)}
						{#if a && b}
							<path d={edgePath(a, b)} class={e.kind} fill="none" />
							{#if e.kind === "delegation" && e.label}
								<text x={(a.x + b.x + a.w) / 2} y={(a.y + b.y + a.h) / 2} class="edge-label">{e.label}</text>
							{/if}
						{/if}
					{/each}
				</svg>
				{#each view.lanes as lane, li (li)}
					{@const g = geo.lanes[li]}
					<div class="lane-head" style:left="0" style:top="{g.box.y}px" style:width="{g.box.w}px">
						<h3>{laneTitle(lane)}</h3>
						{#if lane.paused}<span class="tag">{m.crew_status_paused()}</span>{/if}
						{#if lane.groupId !== null && crew.orgCapOf(lane.hostKey)}
							<button class="edit" onclick={() => editTeams(lane.hostKey, lane.groupId)}>
								{m.crew_org_teams_open({ name: lane.name ?? "" })}
							</button>
						{/if}
						{#if lane.mission}<span class="mission">{lane.mission}</span>{/if}
					</div>
					{#each lane.columns as col, ci (ci)}
						{@const box = g.columns[ci]}
						<div
							class="column"
							style:left="{box.x}px"
							style:top="{box.y}px"
							style:width="{box.w}px"
							style:height="{box.h}px"
						>
							<div class="column-head">
								<span class="team-name">{col.name ?? m.crew_org_no_team()}</span>
								{#if col.teamId !== null && crew.orgCapOf(lane.hostKey)}
									<button
										class="edit"
										title={m.crew_org_edit_team({ name: col.name ?? "" })}
										aria-label={m.crew_org_edit_team({ name: col.name ?? "" })}
										onclick={() => editTeams(lane.hostKey, lane.groupId, col.teamId ?? undefined)}
									>
										<Pencil size={11} />
									</button>
								{/if}
								{#if col.policy}<span class="policy" class:warn={col.policy.error}>
										{policyText(col)}
									</span>{/if}
							</div>
						</div>
						{#each col.nodes as n (n.key)}
							{@const b = geo.cards.get(n.key)}
							{#if b}
								<button
									class="card"
									class:needs={needs(n)}
									data-org={ids.get(n.key)}
									style:left="{b.x}px"
									style:top="{b.y}px"
									style:width="{b.w}px"
									style:height="{b.h}px"
									onclick={() => open(n)}
									onkeydown={(e) => onKey(e, n)}
									aria-label={m.crew_org_card_aria({ name: n.name, role: n.role, state: stateText(n) })}
								>
									<span class="name">{n.name}</span>
									<span class="role">{n.role}</span>
									<span class="state" class:needs={needs(n)}>
										{#if presenceOf(n)}<PresenceChip variant="dot" presence={presenceOf(n)!.presence} />{/if}
										{stateText(n)}
									</span>
									<span class="work">
										{#if n.work}{n.work}{:else if n.queued > 0}{m.crew_org_work_queued({
												count: n.queued,
											})}{/if}
									</span>
								</button>
							{/if}
						{/each}
					{/each}
				{/each}
			</div>
		</div>
		<p class="legend">{m.crew_org_legend()}</p>
	{:else}
		<div class="scroll list">
			{#each view.lanes as lane, li (li)}
				<section aria-label={laneTitle(lane)}>
					<h3>
						{laneTitle(lane)}
						{#if lane.paused}<span class="tag">{m.crew_status_paused()}</span>{/if}
						{#if lane.groupId !== null && crew.orgCapOf(lane.hostKey)}
							<button class="edit" onclick={() => editTeams(lane.hostKey, lane.groupId)}>
								{m.crew_org_teams_open({ name: lane.name ?? "" })}
							</button>
						{/if}
					</h3>
					{#if lane.mission}<p class="mission">{lane.mission}</p>{/if}
					{#each lane.columns as col, ci (ci)}
						<h4>
							{col.name ?? m.crew_org_no_team()}
							{#if col.policy}<span class="policy" class:warn={col.policy.error}>{policyText(col)}</span>{/if}
							{#if col.teamId !== null && crew.orgCapOf(lane.hostKey)}
								<button
									class="edit"
									onclick={() => editTeams(lane.hostKey, lane.groupId, col.teamId ?? undefined)}
								>
									{m.crew_org_edit_team({ name: col.name ?? "" })}
								</button>
							{/if}
						</h4>
						{#if col.mission}<p class="mission">{col.mission}</p>{/if}
						<ul>
							{#each outlineOf(col, (k) => byKey.get(k)?.name) as row (row.node.key)}
								<li style:padding-inline-start="{row.indent * 20}px">
									<button class="row" class:needs={needs(row.node)} onclick={() => open(row.node)}>
										<span class="name">{row.node.name}</span>
										<span class="role">{row.node.role}</span>
										<span class="state" class:needs={needs(row.node)}>
											{#if presenceOf(row.node)}<PresenceChip
													variant="dot"
													presence={presenceOf(row.node)!.presence}
												/>{/if}
											{stateText(row.node)}
										</span>
										{#if row.node.work}<span class="work">
												{row.node.work}
											</span>{:else if row.node.queued > 0}<span class="work">
												{m.crew_org_work_queued({ count: row.node.queued })}
											</span>{/if}
										{#if row.reportsTo}<span class="sub">
												{m.crew_org_reports_to({ name: row.reportsTo })}
											</span>{/if}
										{#if row.node.managerId}<span class="sub">{m.crew_org_manager_outside()}</span>{/if}
										{#each handedTo(row.node) as d, di (di)}
											<span class="sub delegating">
												{m.crew_org_handing_to({ name: d.to.name, title: d.label ?? "" })}
											</span>
										{/each}
									</button>
								</li>
							{:else}
								<li class="none">{m.crew_org_team_empty()}</li>
							{/each}
						</ul>
					{/each}
				</section>
			{/each}
		</div>
	{/if}
</section>

{#if teamsGroup && teamsFor}
	<TeamsDialog bind:open={teamsOpen} hostKey={teamsFor.hostKey} group={teamsGroup} teamId={teamsFor.teamId} />
{/if}

<style>
	.org {
		position: relative;
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
		min-height: 0;
		padding: 0 24px 16px;
		/* The section's own padding already insets the shared header. */
		--view-head-inset: 0px;
	}
	h2 {
		margin: 0;
		font-size: 15px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.modes {
		display: inline-flex;
		gap: 2px;
		padding: 2px;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
	}
	.modes button {
		font: inherit;
		font-size: 12px;
		padding: 3px 10px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.modes button.active {
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		box-shadow: var(--ca-shadow-sm);
	}
	.note-row {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 10px;
	}
	.note-row p {
		margin: 0;
	}
	.note,
	.empty,
	.legend {
		margin: 0 0 10px;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.legend {
		margin: 8px 0 0;
	}
	.scroll {
		flex: 1;
		min-height: 0;
		overflow: auto;
	}
	.canvas {
		position: relative;
	}
	.edges {
		position: absolute;
		inset: 0;
		pointer-events: none;
		overflow: visible;
	}
	.edges path {
		stroke-width: 1.5;
	}
	.edges path.reports {
		stroke: var(--ca-outline-strong, var(--ca-text-secondary));
	}
	.edges path.delegation {
		stroke: var(--ca-brand-main);
		stroke-dasharray: 5 4;
	}
	.edge-label {
		font-size: 10.5px;
		fill: var(--ca-text-secondary);
		text-anchor: middle;
	}
	.lane-head {
		position: absolute;
		display: flex;
		align-items: baseline;
		gap: 10px;
		height: 38px;
		box-sizing: border-box;
		padding-top: 6px;
		min-width: 0;
	}
	h3 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.mission {
		font-size: 12px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	p.mission {
		margin: 2px 0 6px;
		white-space: normal;
	}
	.tag {
		font-size: 11px;
		padding: 1px 6px;
		border-radius: 5px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
	.column {
		position: absolute;
		box-sizing: border-box;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		background: color-mix(in srgb, var(--ca-surface-sunken) 55%, transparent);
	}
	.column-head {
		display: flex;
		align-items: center;
		gap: 6px;
		height: 46px;
		padding: 0 12px;
		font-size: 12px;
	}
	.team-name {
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.policy {
		margin-inline-start: auto;
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
	.policy.warn {
		color: var(--ca-semantic-warning);
	}
	.edit {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		border: none;
		border-radius: 5px;
		background: none;
		color: var(--ca-text-secondary);
		padding: 2px;
		font: inherit;
		font-size: 11px;
		cursor: default;
	}
	.edit:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.card {
		position: absolute;
		box-sizing: border-box;
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 8px 10px;
		text-align: start;
		font: inherit;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 9px;
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		cursor: default;
		overflow: hidden;
	}
	.card:hover,
	.card:focus-visible {
		border-color: var(--ca-brand-main);
		outline: none;
	}
	.card.needs {
		border-color: var(--ca-semantic-warning);
	}
	/* Every line has the height the card's box was sized from (CARD in orgGraph.ts) and never shrinks. */
	.card > :global(span) {
		flex: none;
	}
	.card .name {
		font-size: 13px;
		font-weight: 600;
		line-height: var(--l-name);
	}
	.card .role,
	.card .work {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.card .role {
		line-height: var(--l-role);
	}
	.card .work {
		line-height: var(--l-work);
	}
	.card .state {
		font-size: 11px;
		line-height: var(--l-state);
		color: var(--ca-text-secondary);
	}
	.name {
		font-size: 13px;
		font-weight: 600;
	}
	.role,
	.work {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.state {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.state.needs {
		color: var(--ca-semantic-warning);
		font-weight: 600;
	}
	.list section {
		margin-bottom: 18px;
	}
	h4 {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 12px 0 4px;
		font-size: 12.5px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 4px 10px;
		width: 100%;
		text-align: start;
		font: inherit;
		padding: 6px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		cursor: default;
	}
	.row:hover,
	.row:focus-visible {
		border-color: var(--ca-brand-main);
		outline: none;
	}
	.sub {
		flex-basis: 100%;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.sub.delegating {
		color: var(--ca-brand-main);
	}
	.none {
		font-size: 12px;
		color: var(--ca-text-secondary);
		padding: 2px 10px;
	}
</style>
