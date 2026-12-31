<script lang="ts">
	/** Left sidebar: filter, fixed views, the active project and the collapsible list of the others. */
	import { IconButton, Skeleton, Spinner, toast } from "@codeatlasdev/ui";
	import { primaryKey } from "#lib/keys.ts";
	import { BellRing, Bot, ChevronRight, Columns3, PanelLeftClose, Pin, RefreshCw } from "@lucide/svelte";
	import { onMount } from "svelte";
	import { getCurrentWebview } from "@tauri-apps/api/webview";
	import Tip from "#lib/components/Tip.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { peopleRoom } from "#lib/place/peopleRoom.ts";
	import SidePlace from "#lib/shell/side/SidePlace.svelte";
	import SidePlaces from "#lib/shell/side/SidePlaces.svelte";
	import SideSection from "#lib/shell/side/SideSection.svelte";
	import SideTop from "#lib/shell/side/SideTop.svelte";
	import { IDE, named, register } from "#lib/keymap.svelte.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { spaceSwipe } from "#lib/shell/gestures.ts";
	import { swipe } from "#lib/shell/swipe.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import { docks, toggleSidebar } from "#lib/stores/docks.svelte.ts";
	import { isShown, openAgents } from "#lib/stores/openAgents.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import ProjectHead from "./sidebar/ProjectHead.svelte";
	import SidebarFooter from "./sidebar/SidebarFooter.svelte";
	import AgentRow from "./sidebar/AgentRow.svelte";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import WorktreeRow from "./sidebar/WorktreeRow.svelte";
	import { droppedOn } from "./sidebar/addProject.ts";
	import LooseFiles from "./sidebar/LooseFiles.svelte";
	import { dropAction } from "#lib/openPath.ts";
	import { openPath } from "#lib/ctl.ts";
	import { host } from "#lib/host.ts";
	import { errText, type ProjectView } from "#lib/api.ts";
	import {
		addFolder,
		addProject,
		refreshProjects,
		removeAllMissing,
		removeProject,
		showDiscover,
	} from "./sidebar/projects.ts";
	import { foldUnused, placeOf, stepLabel } from "./sidebar/model.ts";
	import { sidebar } from "./sidebar/state.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { onJump, onAgent }: { onJump?: () => void; onAgent?: (worktreeId: string) => void } = $props();

	let repos = $derived(store.sorted.filter((p) => !p.parent));
	let activeRepo = $derived(repos.find((r) => r.id === shell.activeId) ?? null);
	let filtering = $derived(!!sidebar.filter.trim());
	const lastActive = (r: ProjectView) =>
		Math.max(0, ...[r, ...sidebar.kids(r.id)].map((p) => ws.worktree(p.id)?.lastActivityAt ?? Date.now()));
	let rest = $derived(
		repos
			.filter((r) => r.id !== shell.activeId && (!filtering || sidebar.repoMatches(r)))
			.map((r) => ({ r, place: placeOf(r, lastActive(r), Date.now()) })),
	);
	let others = $derived(rest.filter((x) => x.place === "live").map((x) => x.r));
	let unused = $derived(rest.filter((x) => x.place === "unused").map((x) => x.r));
	/** Projects and worktrees whose folder is not there; the open project stays where it is. */
	let gone = $derived(
		store.sorted.filter((p) => p.missing && p.id !== shell.activeId && sidebar.matches(p, ws.worktree(p.id))),
	);
	let activeKids = $derived(activeRepo ? sidebar.visibleKids(activeRepo.id) : []);
	/** "Other projects" is collapsed by default; a filter opens it so matches are never hidden. */
	let allOpen = $state(false);

	let listOpen = $derived(allOpen || filtering);
	const open = $derived(openAgents());
	const needing = $derived(open.filter((a) => a.state === "blocked" || a.state === "waiting").length);
	const working = $derived(open.filter((a) => a.state === "working").length);
	const waiting = $derived(needing + crewWaiting.count);
	const agentShown = $derived(open.some((a) => isShown(a.tab)));
	/** Agents pass the filter by their own name or by the worktree they work in. */
	const agentsOf = (repoId: string) =>
		open.filter(
			(a) =>
				a.repoId === repoId &&
				(!filtering ||
					a.name.toLowerCase().includes(sidebar.filter.trim().toLowerCase()) ||
					store.projects.some((p) => p.id === a.at && sidebar.matches(p, ws.worktree(p.id)))),
		);
	const byPlace = (list: ReturnType<typeof openAgents>) => {
		const places = new Map<string, typeof list>([["", []]]);
		for (const a of list) {
			const at = store.projects.find((p) => p.id === a.at);
			const host = computers.elsewhere(at?.computer)?.name ?? at?.host?.replace(/^ssh:/, "") ?? "";
			places.set(host, [...(places.get(host) ?? []), a]);
		}
		return [...places];
	};
	/** Worktrees with something of the person's in them: a terminal, an open file, a page. An agent has a line of its own. */
	const inUse = $derived(
		new Set(
			ws.doc.tabs
				.filter((t) => !t.agent && (t.pty || t.kind === "editor" || t.kind === "browser"))
				.map((t) => t.worktreeId),
		),
	);
	const used = (p: ProjectView) =>
		!p.parent ||
		p.pinned ||
		p.running ||
		store.selected === p.id ||
		!!ws.worktree(p.id)?.unread ||
		inUse.has(p.id);
	let hasArchived = $derived(ws.doc.worktrees.some((w) => w.archived));
	/** Any row survives the filter (drives the "no match" hint). */
	let visible = $derived(repos.some(sidebar.repoMatches));

	let refreshing = $state(false);
	async function refresh() {
		refreshing = true;
		await refreshProjects();
		refreshing = false;
	}

	function onkeydown(e: KeyboardEvent) {
		if (!(primaryKey(e) && e.shiftKey && e.key === "Backspace")) return;
		const sel = Object.keys(sidebar.multi).filter((k) => sidebar.multi[k]);
		const ids = sel.length ? sel : sidebar.hovered ? [sidebar.hovered] : [];
		if (!ids.length) return;
		e.preventDefault();
		sidebar.askDelete(ids);
	}

	// Neighbour availability bounds the native swipe: re-push the zones when the spaces change.
	$effect(() => {
		void [shell.activeId, shell.spaceIds];
		pushZones();
	});

	let asideEl: HTMLElement | undefined = $state();
	let dropping = $state(false);

	/**
	 * What a drop does (`dropAction`): a folder on the sidebar is added like a picked one, a file opens wherever it lands
	 * (Tauri delivers native drops, not DOM ones).
	 */
	async function dropped(path: string, onSidebar: boolean) {
		const stat = await host.fsStat(path).catch(() => null);
		if (!stat) return;
		const action = dropAction(stat.kind === "dir" ? "dir" : "file", onSidebar);
		if (action === "add-folder") await addFolder(path);
		else if (action === "open-file") await openPath(path).catch((e) => toast.error(errText(e)));
	}

	onMount(() => {
		const off = getCurrentWebview().onDragDropEvent((e) => {
			const d = e.payload;
			if (d.type === "leave") dropping = false;
			if (d.type !== "over" && d.type !== "enter" && d.type !== "drop") return;
			const rect = asideEl?.getBoundingClientRect();
			const inside = !!rect && droppedOn(rect, d.position, window.devicePixelRatio);
			dropping = inside && d.type !== "drop";
			if (d.type === "drop") for (const path of new Set(d.paths)) void dropped(path, inside);
		});
		return () => void off.then((u) => u());
	});

	/** Hidden, this sidebar is on screen only as a peek from the edge: the button keeps it there. */
	let hideLabel = $derived(docks.sidebar ? m.sidebar_hide_sidebar() : m.shell_chrome_pin_sidebar());

	onMount(() =>
		register(
			named([
				{
					id: "atlas::AddProject",
					on: IDE,
					label: () => m.shell_home_no_project_add_project(),
					run: () => void addProject(),
				},
				{
					id: "atlas::RemoveProject",
					on: IDE,
					label: () => m.sidebar_command_remove_project(),
					run: () => activeRepo && void removeProject(activeRepo.id),
					when: () => !!activeRepo,
				},
				{
					id: "atlas::DiscoverProjects",
					on: IDE,
					label: () => m.shell_home_no_project_discover(),
					run: () => void showDiscover(),
				},
				{
					id: "atlas::RefreshProjects",
					on: IDE,
					label: () => m.sidebar_refresh_projects(),
					run: () => void refresh(),
				},
				{
					id: "atlas::RemoveMissingProjects",
					on: IDE,
					label: () => m.sidebar_command_remove_missing(),
					run: () => void removeAllMissing(),
					when: () => store.missing.length > 0,
				},
			]),
		),
	);
</script>

<svelte:window {onkeydown} />

<aside class="sidebar" class:dropping data-tour="sidebar" bind:this={asideEl} use:swipe={spaceSwipe()}>
	<SideTop
		bind:filter={sidebar.filter}
		placeholder={m.sidebar_filter_worktrees()}
		jumpLabel={m.shell_commands_jump()}
		onjump={() => onJump?.()}
	>
		{#snippet actions()}
			<Tip label={hideLabel} command="shell::ToggleSidebar" side="bottom">
				{#snippet child(props)}
					<IconButton
						{...props}
						class="hide-btn"
						data-tour="sidebar-toggle"
						variant="ghost"
						size="sm"
						aria-label={hideLabel}
						onclick={toggleSidebar}
					>
						{#if docks.sidebar}<PanelLeftClose size={15} />{:else}<Pin size={14} />{/if}
					</IconButton>
				{/snippet}
			</Tip>
			<Tip label={m.sidebar_refresh_projects()} command="atlas::RefreshProjects" side="bottom">
				{#snippet child(props)}
					<IconButton
						{...props}
						class="refresh-btn"
						variant="ghost"
						size="sm"
						aria-label={m.sidebar_refresh_projects()}
						disabled={refreshing}
						onclick={refresh}
					>
						{#if refreshing}<Spinner size={13} />{:else}<RefreshCw size={14} />{/if}
					</IconButton>
				{/snippet}
			</Tip>
		{/snippet}
	</SideTop>
	<nav class="list">
		<SidePlaces>
			<SidePlace
				icon={Bot}
				label={m.shell_commands_agents()}
				active={ws.view === "agents"}
				count={working}
				onclick={() => (ws.view = "agents")}
			/>
			{#if crewWaiting.mates.length}
				<SidePlace
					icon={Columns3}
					label={m.crew_workspace_view_bar_board()}
					active={ws.view === "crew" && crewView.value === "board"}
					onclick={() => void import("#lib/crew/crewViews.ts").then(({ showView }) => showView("board"))}
				/>
			{/if}
			<!-- One list of what waits, agents of this computer and crewmates alike: there only when something does. -->
			{#if waiting > 0 || ws.view === "waiting"}
				<SidePlace
					icon={BellRing}
					label={m.chat_decision_region()}
					active={ws.view === "waiting"}
					count={waiting}
					waiting
					onclick={() => (ws.view = "waiting")}
				/>
			{/if}
		</SidePlaces>
		<LooseFiles />
		{#if activeRepo}
			<ProjectHead r={activeRepo} active {onAgent} />
			<Lazy
				load={() => import("#lib/place/ProjectPeople.svelte")}
				props={{ project: activeRepo, filter: sidebar.filter }}
			>
				{#snippet pending()}<div
						class="people-room"
						style:height="{peopleRoom(activeRepo.id)}px"
					></div>{/snippet}
			</Lazy>
			{#if !activeRepo.missing && (agentsOf(activeRepo.id).length || activeKids.length)}
				<!-- Its "+" (shown on the section) loads after the first screen; the title does not move when it arrives. -->
				<Lazy
					load={() => import("#lib/place/SectionHead.svelte")}
					props={{ label: m.place_work(), project: activeRepo, kind: "work" as const }}
				>
					{#snippet pending()}<span class="side-title side-head">{m.place_work()}</span>{/snippet}
				</Lazy>
			{/if}
			{@render inside(activeRepo.id, activeRepo.missing ? [] : [activeRepo, ...activeKids])}
			{@render creating(activeRepo.id)}
		{/if}
		{#if others.length}
			<SideSection
				label={activeRepo ? m.sidebar_other_projects() : m.shell_chrome_space_dots_projects()}
				count={others.length}
				open={listOpen}
				ontoggle={() => (allOpen = !allOpen)}
			/>
			{#if listOpen}
				{#each others as r (r.id)}{@render project(r)}{/each}
			{/if}
		{/if}
		{#if unused.length}
			{@render group("unused", m.sidebar_group_unused(), unused.length)}
			{#if sidebar.openGroups.unused || filtering}
				{#each unused as r (r.id)}{@render project(r)}{/each}
			{/if}
		{/if}
		{#if gone.length}
			{@render group("gone", m.sidebar_not_found(), gone.length)}
			{#if sidebar.openGroups.gone || filtering}
				<p class="hint">{m.sidebar_group_gone_note()}</p>
				<button class="clear" onclick={removeAllMissing}>{m.sidebar_group_gone_action()}</button>
				{#each gone as p (p.id)}
					{#if p.parent}<WorktreeRow {p} {onAgent} />{:else}<ProjectHead
							r={p}
							active={false}
							{onAgent}
						/>{/if}
				{/each}
			{/if}
		{/if}
		<Lazy load={() => import("#lib/place/SidebarCrew.svelte")} props={{ filter: sidebar.filter }} />
		{#if !store.loaded}
			<div class="skeleton" aria-busy="true">
				{#each [0, 1, 2, 3] as i (i)}<Skeleton
						variant="rounded"
						height={22}
						width={i === 0 ? "55%" : "85%"}
					/>{/each}
			</div>
		{:else if repos.length === 0}
			<p class="hint">{m.sidebar_no_projects()}</p>
		{:else if filtering && !visible}
			<p class="hint">{m.sidebar_no_match({ filter: sidebar.filter.trim() })}</p>
		{/if}
	</nav>
	{#if hasArchived}
		<div class="archived">
			<!-- Only with archived worktrees: the box keeps the control's height while it loads. -->
			<Lazy load={() => import("./sidebar/ShowArchived.svelte")} props={{}}>
				{#snippet pending()}<div class="archived-pending"></div>{/snippet}
			</Lazy>
		</div>
	{/if}
	<SidebarFooter />
</aside>

{#snippet project(r: ProjectView)}
	<ProjectHead {r} active={false} {onAgent} />
	{@render inside(r.id, sidebar.openRepos[r.id] || filtering ? sidebar.visibleKids(r.id) : [])}
	{@render creating(r.id)}
{/snippet}

<!-- Who works in the project comes first, wherever its tab is; then the worktrees in use; the rest is one line. -->
{#snippet inside(repoId: string, rows: ProjectView[])}
	{@const { shown, folded } = filtering ? { shown: rows, folded: [] } : foldUnused(rows, used)}
	<!-- By where they run: this computer first, then each SSH host under its name. -->
	{#each byPlace(agentsOf(repoId)) as [host, list] (host)}
		{#if host}<span class="side-title place">{host}</span>{/if}
		{#each list as a (a.tab.id)}<AgentRow {a} />{/each}
	{/each}
	{#each shown as p (p.id)}<WorktreeRow {p} {onAgent} {agentShown} />{/each}
	{#if folded.length}
		{@const all = !!sidebar.openRest[repoId]}
		<button
			class="item nested side-row rest"
			aria-expanded={all}
			onclick={() => (sidebar.openRest[repoId] = !all)}
		>
			<span class="glyph"><ChevronRight size={11} class="chev {all ? 'open' : ''}" /></span>
			{m.sidebar_more_worktrees({ count: folded.length })}
		</button>
		{#if all}
			{#each folded as p (p.id)}<WorktreeRow {p} {onAgent} {agentShown} />{/each}
		{/if}
	{/if}
{/snippet}

{#snippet group(key: "unused" | "gone", label: string, count: number)}
	{@const open = sidebar.openGroups[key] || filtering}
	<SideSection {label} {count} {open} ontoggle={() => (sidebar.openGroups[key] = !open)} />
{/snippet}

{#snippet creating(repoId: string)}
	{#each Object.values(worktrees.creations).filter((c) => c.repoId === repoId) as c (c.id)}
		<div class="item creating nested">
			<span class="glyph"><Spinner size={11} /></span>
			<span class="name">{c.name}<small class="branch">{stepLabel(c.step)}</small></span>
		</div>
	{/each}
{/snippet}

<style>
	.sidebar {
		width: 100%;
		height: 100%;
		display: flex;
		flex-direction: column;
		/* The theme's own ground, opaque (theme/ground.ts): text contrast is a property of the theme tokens, never of the
		   wallpaper or macOS appearance. */
		background: var(--ca-surface-sunken);
	}
	/* A folder is being dragged over: it will be added. */
	.sidebar.dropping {
		box-shadow: inset 0 0 0 2px var(--ca-brand-main);
	}
	/* Hidden until the sidebar is hovered, like Arc's chrome. */
	.sidebar :global(.hide-btn),
	.sidebar :global(.refresh-btn) {
		opacity: 0;
		transition: opacity var(--dur) var(--ease);
	}
	.sidebar:hover :global(.hide-btn),
	.sidebar:hover :global(.refresh-btn),
	.sidebar :global(.hide-btn:focus-visible),
	.sidebar :global(.refresh-btn:focus-visible) {
		opacity: 1;
	}
	.list {
		flex: 1;
		overflow-y: auto;
		/* A scrollbar that takes room (a mouse) never pushes the rows aside when the crew arrives. */
		scrollbar-gutter: stable;
		padding: 0 10px;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	/* The gap under the places is theirs; the project that follows adds none of its own. */
	.list :global(.side-places + .project) {
		margin-top: 0;
	}
	.skeleton {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px 8px;
	}
	.hint {
		margin: 0;
		padding: 12px 8px;
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.clear {
		align-self: flex-start;
		margin: 0 8px 4px;
		border: 0;
		padding: 0;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.clear:hover {
		color: var(--ca-text-primary);
		text-decoration: underline;
	}
	.archived {
		padding: 6px 18px;
	}
	.archived-pending {
		height: var(--ca-space-7);
	}

	/* Row base shared by the "creating" placeholders and the worktree rows (their hover and selection: side.css). */
	.list :global(.item) {
		position: relative;
		display: flex;
		align-items: center;
		gap: 9px;
		height: 30px;
		padding: 0 8px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.list :global(.item.nested) {
		margin-left: 22px;
		height: 28px;
	}
	.item.creating {
		color: var(--ca-text-secondary);
	}
	.place {
		margin-left: 30px;
		padding-block: 4px 2px;
	}
	/* The list under the project never gives its room up. */
	.people-room {
		flex: none;
	}
	.rest {
		border: 0;
		background: none;
		font-family: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	.rest .glyph {
		position: relative;
		top: 0.75px;
	}
	.rest :global(.chev) {
		transition: transform var(--dur-fast) var(--ease);
	}
	.rest :global(.chev.open) {
		transform: rotate(90deg);
	}
	@media (prefers-reduced-motion: reduce) {
		.rest :global(.chev) {
			transition: none;
		}
	}
	/* The name takes its width first; chips beside it give way before it does. */
	.list :global(.name) {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 500;
	}
	.list :global(.glyph) {
		width: 14px;
		display: inline-flex;
		justify-content: center;
		color: var(--ca-text-disabled);
		font-size: 11px;
		font-weight: 700;
	}
	/* On the project's colour the faint one is lost. */
	.list :global([data-on] .glyph) {
		color: var(--ca-text-secondary);
	}
	.list :global(.branch) {
		margin-left: 6px;
		font-size: 10.5px;
		font-weight: 400;
		color: var(--ca-text-secondary);
	}
	.list :global(.count) {
		font-size: 11px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	/* `PR #12 · merged`, `ssh:long-host-name`, `+2`: a tag never pushes the name out of the row. It keeps its content up
	   to a cap and then truncates with an ellipsis. */
	.list :global(.chip) {
		flex: 0 8 auto;
		min-width: 3em;
		max-width: 45%;
		overflow: hidden;
		text-overflow: ellipsis;
		font-size: 10px;
		padding: 0 5px;
		border-radius: 4px;
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.list :global(.hover-btn) {
		display: none;
		align-items: center;
		justify-content: center;
		width: 22px;
		height: 22px;
		border: 0;
		border-radius: 6px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
		cursor: pointer;
	}
	.list :global(.hover-btn:hover) {
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
	}
</style>
