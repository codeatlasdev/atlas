<script lang="ts">
	/** Left sidebar: filter, fixed views, the active project and the collapsible list of the others. */
	import { Checkbox, IconButton, Kbd, Skeleton, Spinner, toast } from "@codeatlasdev/ui";
	import { primaryKey } from "#lib/keys.ts";
	import { Bot, ChevronRight, LayoutDashboard, PanelLeftClose, Pin, RefreshCw } from "@lucide/svelte";
	import { onMount } from "svelte";
	import { getCurrentWebview } from "@tauri-apps/api/webview";
	import SearchField from "#lib/components/SearchField.svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { liveShortcut, named, register } from "#lib/keymap.svelte.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { spaceSwipe } from "#lib/shell/gestures.ts";
	import { swipe } from "#lib/shell/swipe.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { docks, toggleSidebar } from "#lib/stores/docks.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import ProjectHead from "./sidebar/ProjectHead.svelte";
	import SidebarFooter from "./sidebar/SidebarFooter.svelte";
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
	import { placeOf, stepLabel } from "./sidebar/model.ts";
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
	let workingCount = $derived(
		ws.doc.tabs.filter((t) => t.agent && agents.status[t.id]?.state === "working").length,
	);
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
					label: () => m.shell_home_no_project_add_project(),
					run: () => void addProject(),
				},
				{
					id: "atlas::RemoveProject",
					label: () => m.sidebar_command_remove_project(),
					run: () => activeRepo && void removeProject(activeRepo.id),
					when: () => !!activeRepo,
				},
				{
					id: "atlas::DiscoverProjects",
					label: () => m.shell_home_no_project_discover(),
					run: () => void showDiscover(),
				},
				{
					id: "atlas::RefreshProjects",
					label: () => m.sidebar_refresh_projects(),
					run: () => void refresh(),
				},
				{
					id: "atlas::RemoveMissingProjects",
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
	<div class="drag" data-tauri-drag-region>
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
	</div>
	<div class="filter">
		<SearchField
			compact
			clearable
			label={m.sidebar_clear_filter()}
			placeholder={m.sidebar_filter_worktrees()}
			bind:value={sidebar.filter}
			onkeydown={(e) => e.key === "Escape" && ((sidebar.filter = ""), e.currentTarget.blur())}
		/>
		<Tip label={m.shell_commands_jump()} command="atlas::Jump" side="bottom">
			{#snippet child(props)}
				<button
					{...props}
					class="jump"
					data-tour="palette"
					aria-label={m.shell_commands_jump()}
					onclick={() => onJump?.()}
				>
					{#if liveShortcut("atlas::Jump")}<Kbd>{liveShortcut("atlas::Jump")}</Kbd>{/if}
				</button>
			{/snippet}
		</Tip>
	</div>
	<nav class="list">
		<button class="item fixed" class:active={ws.view === "agents"} onclick={() => (ws.view = "agents")}>
			<Bot size={13} /><span class="name">{m.shell_commands_agents()}</span>
			{#if workingCount}<span class="count">{workingCount}</span>{/if}
		</button>
		<button class="item fixed" class:active={ws.view === "dashboard"} onclick={() => (ws.view = "dashboard")}>
			<LayoutDashboard size={13} /><span class="name">{m.shell_commands_dashboard()}</span>
		</button>
		<!-- Hidden, the sidebar owns the left edge and the rail's hot zone is off (WorkspaceRail): its way to the crew is here. -->
		{#if !docks.sidebar}
			<button class="item fixed" onclick={() => (ws.appMode = "crew")}>
				<CrewFlag size={14} /><span class="name">{m.shell_chrome_workspace_rail_atlas_crew_workspace()}</span>
				{#if crew.needsYouCount}<span class="count">{crew.needsYouCount}</span>{/if}
			</button>
		{/if}
		<LooseFiles />
		{#if activeRepo}
			<ProjectHead r={activeRepo} active {onAgent} />
			{#if activeKids.length}
				{#each [activeRepo, ...activeKids] as p (p.id)}<WorktreeRow {p} {onAgent} />{/each}
			{/if}
			{@render creating(activeRepo.id)}
		{/if}
		{#if others.length}
			<button class="section" aria-expanded={listOpen} onclick={() => (allOpen = !allOpen)}>
				<ChevronRight size={11} class="chev {listOpen ? 'open' : ''}" />
				<span>{activeRepo ? m.sidebar_other_projects() : m.shell_chrome_space_dots_projects()}</span>
				<span class="count">{others.length}</span>
			</button>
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
			<Checkbox bind:checked={sidebar.showArchived} label={m.sidebar_show_archived()} />
		</div>
	{/if}
	<SidebarFooter onDiscover={showDiscover} />
</aside>

{#snippet project(r: ProjectView)}
	<ProjectHead {r} active={false} {onAgent} />
	{#if sidebar.openRepos[r.id] || filtering}
		{#each sidebar.visibleKids(r.id) as p (p.id)}<WorktreeRow {p} {onAgent} />{/each}
	{/if}
	{@render creating(r.id)}
{/snippet}

{#snippet group(key: "unused" | "gone", label: string, count: number)}
	{@const open = sidebar.openGroups[key] || filtering}
	<button class="section" aria-expanded={open} onclick={() => (sidebar.openGroups[key] = !open)}>
		<ChevronRight size={11} class="chev {open ? 'open' : ''}" />
		<span>{label}</span>
		<span class="count">{count}</span>
	</button>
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
	.drag {
		height: calc(var(--window-pad) + var(--title-row));
		box-sizing: border-box;
		padding-top: var(--window-pad);
		flex-shrink: 0;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		padding-right: 10px;
	}
	/* Windows and Linux: the page's own title row above, no traffic lights to clear. */
	:global(html.opaque-window) .drag {
		height: 36px;
		padding-top: 0;
	}
	/* Hidden until the sidebar is hovered, like Arc's chrome. */
	.drag :global(.hide-btn),
	.drag :global(.refresh-btn) {
		opacity: 0;
		transition: opacity var(--dur) var(--ease);
	}
	.sidebar:hover .drag :global(.hide-btn),
	.sidebar:hover .drag :global(.refresh-btn),
	.drag :global(.hide-btn:focus-visible),
	.drag :global(.refresh-btn:focus-visible) {
		opacity: 1;
	}
	.filter {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 0 12px 8px;
	}
	.jump {
		border: 0;
		background: none;
		padding: 0;
	}
	/* The keycap is a label of this button: trim its line box to the caps and give the leading back on both sides, as the
	   kit does for its own controls (base.css), and keep its edges equal. Else the label rides above or below the middle
	   by a font-dependent half pixel, which the kit's optical-center audit reports. */
	.jump :global(.ca-kbd) {
		border-bottom-width: var(--ca-border-width);
	}
	@supports (text-box: trim-both cap alphabetic) {
		.jump :global(.ca-kbd) {
			text-box: trim-both cap alphabetic;
			padding-block: 4px;
		}
	}
	.list {
		flex: 1;
		overflow-y: auto;
		padding: 0 10px;
		display: flex;
		flex-direction: column;
		gap: 1px;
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
	.section {
		display: flex;
		align-items: center;
		gap: 4px;
		height: 24px;
		margin-top: 10px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 11px;
		font-weight: 650;
		letter-spacing: 0.02em;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	.section:hover {
		color: var(--ca-text-primary);
	}
	.section .count {
		margin-left: auto;
	}
	.section :global(.chev) {
		transition: transform var(--dur-fast) var(--ease);
	}
	.section :global(.chev.open) {
		transform: rotate(90deg);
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

	/* Row base shared by the fixed views, "creating" placeholders and the worktree rows. */
	.list :global(.item) {
		position: relative;
		display: flex;
		align-items: center;
		gap: 9px;
		height: 30px;
		padding: 0 8px;
		border-radius: 7px;
		font-size: 13px;
		color: var(--ca-text-primary);
		outline: none;
		transition: background 150ms ease-out;
	}
	.list :global(.item:hover) {
		background: var(--ca-vibrancy-fill);
	}
	.list :global(.item.nested) {
		margin-left: 22px;
		height: 28px;
	}
	.item.fixed {
		width: 100%;
		border: 0;
		background: none;
		font: inherit;
		text-align: left;
	}
	.item.fixed.active {
		background: color-mix(in oklab, var(--ca-text-primary) 11%, transparent);
	}
	.item.creating {
		color: var(--ca-text-secondary);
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
