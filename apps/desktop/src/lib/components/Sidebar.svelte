<script lang="ts">
	/** Left sidebar: filter, fixed views, the open project and what is open in it. The other projects are in the strip below. */
	import { IconButton, Skeleton, Spinner, toast } from "@codeatlasdev/ui";
	import { primaryKey } from "#lib/keys.ts";
	import {
		BellRing,
		Bot,
		ChevronRight,
		Columns3,
		MessageSquarePlus,
		PanelLeftClose,
		Pin,
	} from "@lucide/svelte";
	import { onMount } from "svelte";
	import { getCurrentWebview } from "@tauri-apps/api/webview";
	import Tip from "#lib/components/Tip.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { keepPeopleRoom, peopleRoom } from "#lib/place/peopleRoom.ts";
	import SidePlace from "#lib/shell/side/SidePlace.svelte";
	import SidePlaces from "#lib/shell/side/SidePlaces.svelte";
	import SideSection from "#lib/shell/side/SideSection.svelte";
	import SideTop from "#lib/shell/side/SideTop.svelte";
	import { IDE, named, register, runCommand } from "#lib/keymap.svelte.ts";
	import { filesDragged } from "#lib/shell/fileDrop.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { spaceSwipe } from "#lib/shell/gestures.ts";
	import { swipe } from "#lib/shell/swipe.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import { docks, toggleSidebar } from "#lib/stores/docks.svelte.ts";
	import { openAgents, openWork } from "#lib/stores/openAgents.ts";
	import { here } from "#lib/shell/here.svelte.ts";
	import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { dropItem } from "#lib/folders/drag.ts";
	import { chatItem, folders } from "#lib/folders/folders.svelte.ts";
	import ProjectHead from "./sidebar/ProjectHead.svelte";
	import SidebarFooter from "./sidebar/SidebarFooter.svelte";
	import WorkList from "./sidebar/WorkList.svelte";
	import { droppedOn } from "./sidebar/addProject.ts";
	import { loose } from "#lib/stores/loose.svelte.ts";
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
	import { heldBy } from "#lib/shell/side/held.ts";
	import { insideOf } from "#lib/shell/side/inside.ts";
	import { chats } from "#lib/sessions/chats.svelte.ts";
	import { entriesOf, runningClosed } from "#lib/sessions/rows.ts";
	import { sidebar } from "./sidebar/state.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { onJump, onAgent }: { onJump?: () => void; onAgent?: (worktreeId: string) => void } = $props();

	let repos = $derived(store.sorted.filter((p) => !p.parent));
	/** In a server, the sidebar is that server's; filtering searches the projects as everywhere. */
	const inServer = $derived(
		here.place.kind === "server" && !sidebar.filter.trim() ? here.place.key : undefined,
	);
	/** The open project, shown as such only while the person is in it or on a view of everything. */
	let activeRepo = $derived(
		inServer === undefined ? (repos.find((r) => r.id === shell.activeId) ?? null) : null,
	);
	/** Folders are of projects of this computer. */
	const folderRoot = $derived(
		activeRepo && !activeRepo.host && !activeRepo.missing ? activeRepo.root : undefined,
	);
	$effect(() => {
		if (!folderRoot) return;
		void folders.load(folderRoot);
		chats.watch();
	});
	$effect(() => {
		if (!folderRoot || !chats.answered) return;
		chats.keep(new Set([...folders.pins(folderRoot), ...folders.of(folderRoot).flatMap((f) => f.items)]));
	});
	let looseOver = $state(false);
	/** The folders load with the first of them; their room is remembered, so the rows under them stay put. */
	const foldersRoom = $derived(`folders:${activeRepo?.id}`);
	let foldersHeight = $state(0);
	$effect(() => {
		if (foldersHeight) keepPeopleRoom(foldersRoom, foldersHeight);
	});
	/** The channels arrive after the first screen too, in the room they had. */
	const channelsRoom = $derived(`channels:${activeRepo?.id}`);
	let channelsHeight = $state<number>();
	$effect(() => {
		// Nothing yet is not "no channels": the room of last time stays until they are there.
		if (channelsHeight) keepPeopleRoom(channelsRoom, channelsHeight);
	});
	let filtering = $derived(!!sidebar.filter.trim());
	const lastActive = (r: ProjectView) =>
		Math.max(0, ...[r, ...sidebar.kids(r.id)].map((p) => ws.worktree(p.id)?.lastActivityAt ?? Date.now()));
	const open = $derived(openAgents());
	const work = $derived(openWork(open));
	/** A project's rows that pass the filter. */
	const rowsOf = (repoId: string) => work.filter((a) => a.repoId === repoId && sidebar.matchesRow(a));
	const repoShown = (r: ProjectView) => sidebar.matchesProject(r) || rowsOf(r.id).length > 0;
	let rest = $derived(
		repos
			.filter((r) => r.id !== shell.activeId && (!filtering || repoShown(r)))
			.map((r) => ({ r, place: placeOf(r, lastActive(r), Date.now()) })),
	);
	let others = $derived(rest.filter((x) => x.place === "live").map((x) => x.r));
	let unused = $derived(rest.filter((x) => x.place === "unused").map((x) => x.r));
	/** Projects whose folder is not there; the open one stays where it is, and its worktrees are in its page. */
	let gone = $derived(repos.filter((p) => p.missing && p.id !== shell.activeId && sidebar.matchesProject(p)));
	const needing = $derived(open.filter((a) => a.state === "blocked" || a.state === "waiting").length);
	const working = $derived(open.filter((a) => a.state === "working").length);
	const waiting = $derived(needing + crewWaiting.count);
	/** Any project survives the filter (drives the "no match" hint). */
	let visible = $derived(repos.some(repoShown));

	/** The chat on screen, as a folder or a pin names it. */
	function focusedChat(): string | undefined {
		const conversation =
			ws.view === "worktree" ? ws.focusedTab(ws.selected?.id ?? "")?.conversation : undefined;
		return conversation ? chatItem(conversation) : undefined;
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
		/** Whether what is held over the window is a file: a row dragged inside the app brings no path. */
		let files = true;
		const off = getCurrentWebview().onDragDropEvent((e) => {
			const d = e.payload;
			if (d.type === "enter") files = d.paths?.length !== 0;
			if (!files) return void (dropping = false);
			if (filesDragged(d, window.devicePixelRatio)) return void (dropping = false);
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
					run: () => void refreshProjects(),
				},
				{
					id: "atlas::PinChat",
					on: IDE,
					label: () => m.sidebar_pin_command(),
					run: () => {
						const item = focusedChat();
						if (folderRoot && item) void folders.pin(folderRoot, item, !folders.isPinned(folderRoot, item));
					},
					when: () => !!folderRoot && !!focusedChat() && folders.supported,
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

<aside class="sidebar" class:dropping data-tour="sidebar" bind:this={asideEl} use:swipe={spaceSwipe()}>
	<SideTop
		bind:filter={sidebar.filter}
		placeholder={m.sidebar_filter_work()}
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
						{#if docks.sidebar}<PanelLeftClose size={14} />{:else}<Pin size={14} />{/if}
					</IconButton>
				{/snippet}
			</Tip>
		{/snippet}
	</SideTop>
	<nav class="list">
		<SidePlaces>
			<!-- First, whatever is on screen: everything else here is found by having talked to somebody. -->
			{#if ws.selected && !ws.selected.hostId && inServer === undefined}
				<SidePlace
					icon={MessageSquarePlus}
					label={m.project_chat_new()}
					onclick={() => runCommand("atlas::NewAgentChat")}
				/>
			{/if}
			<SidePlace
				icon={Bot}
				label={m.shell_commands_agents()}
				active={ws.view === "agents"}
				count={working}
				onclick={() => (ws.view = "agents")}
			/>
			{#if crewWaiting.any}
				<SidePlace
					icon={Columns3}
					label={m.crew_workspace_view_bar_board()}
					active={here.page?.id.startsWith("board:") ?? false}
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
		{#if inServer !== undefined}
			<Lazy load={() => import("#lib/place/ServerSide.svelte")} props={{ hostKey: inServer }} />
		{/if}
		{#if loose.recent.length}
			<Lazy load={() => import("./sidebar/LooseFiles.svelte")} props={{}} />
		{/if}
		{#if activeRepo}
			{@const rows = rowsOf(activeRepo.id)}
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
			{@const root = folderRoot}
			{@const listed = new Set(
				root ? [...folders.pins(root), ...folders.of(root).flatMap((f) => f.items)] : [],
			)}
			{@const loose = rows.filter((a) => !(a.tab.conversation && listed.has(chatItem(a.tab.conversation))))}
			{@const pins = root ? entriesOf(folders.pins(root), rows, (c) => chats.of(c)) : []}
			<!-- Closed, and its turn still runs: in sight until it rests. -->
			{@const running = root
				? runningClosed(
						chats.list,
						rows,
						listed,
						new Set([activeRepo.root, ...sidebar.kids(activeRepo.id).map((p) => p.root)]),
					)
				: []}
			{@const kept = ws.doc.detached.some((t) => ws.worktree(t.worktreeId)?.repoId === activeRepo.id)}
			{#if root}
				<div class="folders" bind:clientHeight={channelsHeight}>
					<Lazy
						load={() => import("#lib/channels/ChannelList.svelte")}
						props={{ root, filter: sidebar.filter }}
					>
						{#snippet pending()}<div style:height="{peopleRoom(channelsRoom)}px"></div>{/snippet}
					</Lazy>
				</div>
			{/if}
			{#if !activeRepo.missing && (rows.length || kept || pins.length || running.length || (root && folders.of(root).length))}
				<!-- Its "+" (shown on the section) loads after the first screen; the title does not move when it arrives. -->
				<Lazy
					load={() => import("#lib/place/SectionHead.svelte")}
					props={{ label: m.place_work(), project: activeRepo, kind: "work" as const }}
				>
					{#snippet pending()}<span class="side-title side-head">{m.place_work()}</span>{/snippet}
				</Lazy>
				{#if root && pins.length}
					<!-- Pinned comes first, open or closed, whatever folder it is in. -->
					<div class="folders" role="group" aria-label={m.sidebar_pinned()}>
						<span class="pins-title"><Pin size={10} aria-hidden="true" />{m.sidebar_pinned()}</span>
						<Lazy
							load={() => import("#lib/sessions/Entries.svelte")}
							props={{ entries: pins, twins: new Set<string>(), root }}
						>
							<!-- A row is 28px and the list's gap 1px. -->
							{#snippet pending()}<div style:height="{pins.length * 29}px"></div>{/snippet}
						</Lazy>
					</div>
				{/if}
				{#if root && folders.of(root).length}
					<div class="folders" bind:clientHeight={foldersHeight}>
						<Lazy
							load={() => import("#lib/folders/FolderList.svelte")}
							props={{ root, rows, filter: sidebar.filter }}
						>
							{#snippet pending()}<div style:height="{peopleRoom(foldersRoom)}px"></div>{/snippet}
						</Lazy>
					</div>
				{/if}
				<div
					class="unfiled"
					class:over={looseOver}
					role="presentation"
					{...dropItem(
						(item) => root && void folders.put(root, item, null),
						(is) => (looseOver = is),
					)}
				>
					<WorkList rows={loose} repoId={activeRepo.id} {root} />
					{#if root && running.length}
						<Lazy
							load={() => import("#lib/sessions/Entries.svelte")}
							props={{
								entries: running.map((closed) => ({ key: closed.conversation, closed })),
								twins: new Set<string>(),
								root,
							}}
						/>
					{/if}
					{#if kept}
						<Lazy
							load={() => import("#lib/sessions/DetachedRows.svelte")}
							props={{ repoId: activeRepo.id }}
						/>
					{/if}
				</div>
			{/if}
			{@render creating(activeRepo.id)}
		{/if}
		<!-- The strip at the bottom has every project in use; here they are only when they are looked for. -->
		{#if filtering && others.length}
			<span class="side-title side-head">{m.sidebar_other_projects()}</span>
			{#each others as r (r.id)}{@render project(r)}{/each}
		{/if}
		{#if unused.length && inServer === undefined}
			{@render group("unused", m.sidebar_group_unused(), unused)}
			{#if sidebar.openGroups.unused || filtering}
				{#each unused as r (r.id)}{@render project(r)}{/each}
			{/if}
		{/if}
		{#if gone.length && inServer === undefined}
			{@render group("gone", m.sidebar_not_found(), gone)}
			{#if sidebar.openGroups.gone || filtering}
				<p class="hint">{m.sidebar_group_gone_note()}</p>
				<button class="clear" onclick={removeAllMissing}>{m.sidebar_group_gone_action()}</button>
				{#each gone as p (p.id)}<ProjectHead r={p} active={false} {onAgent} />{/each}
			{/if}
		{/if}
		{#if inServer === undefined}
			<Lazy load={() => import("#lib/place/SidebarCrew.svelte")} props={{ filter: sidebar.filter }} />
		{/if}
		{#if inServer !== undefined}
			<!-- Nothing about projects here. -->
		{:else if !store.loaded}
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
	<SidebarFooter />
</aside>

<!-- Closed, another project still shows what waits for the person or works; open, everything in it. -->
{#snippet project(r: ProjectView)}
	{@const open = !!sidebar.openRepos[r.id] || filtering}
	<ProjectHead {r} active={false} {onAgent} />
	{#if !r.missing}
		<WorkList
			rows={open
				? rowsOf(r.id)
				: rowsOf(r.id).filter((a) => a.state === "blocked" || a.state === "waiting" || a.state === "working")}
			repoId={r.id}
			empty={open && !filtering}
		/>
	{/if}
	{@render creating(r.id)}
{/snippet}

{#snippet group(key: "unused" | "gone", label: string, projects: ProjectView[])}
	{@const open = sidebar.openGroups[key] || filtering}
	<SideSection
		{label}
		count={projects.length}
		{open}
		held={open ? undefined : heldBy(projects.flatMap((r) => rowsOf(r.id)).map(insideOf.row))}
		ontoggle={() => (sidebar.openGroups[key] = !open)}
	/>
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
	.sidebar :global(.hide-btn) {
		opacity: 0;
		transition: opacity var(--dur) var(--ease);
	}
	.sidebar:hover :global(.hide-btn),
	.sidebar :global(.hide-btn:focus-visible) {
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
	/* The rows of worktrees being created. */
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
	.pins-title {
		display: flex;
		align-items: center;
		gap: 5px;
		height: 20px;
		padding-left: 22px;
		font-size: 11px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	.folders {
		flex: none;
		display: flex;
		flex-direction: column;
	}
	/* Dropped here, a thing leaves its folder: a little room under the last row takes it. */
	.unfiled {
		flex: none;
		min-height: 10px;
		border-radius: 8px;
	}
	.unfiled.over {
		background: color-mix(in oklab, var(--ca-brand-main) 12%, transparent);
	}
	/* The list under the project never gives its room up. */
	.people-room {
		flex: none;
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
