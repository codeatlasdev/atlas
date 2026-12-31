<script lang="ts">
	import Contain from "#lib/errors/Contain.svelte";
	import DockResizer from "#lib/components/DockResizer.svelte";
	import Explorer from "#lib/components/Explorer.svelte";
	import PaneTree from "#lib/components/panes/PaneTree.svelte";
	import TabGroupView from "#lib/components/panes/TabGroupView.svelte";
	import SearchDock from "#lib/search/SearchDock.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import RightDock from "#lib/shell/RightDock.svelte";
	import { docks, showExplorerOnce } from "#lib/stores/docks.svelte.ts";
	import { prefs } from "#lib/stores/prefs.svelte.ts";
	import { leaves, ws } from "#lib/stores/workspace.svelte.ts";
	import { untrack } from "svelte";
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import LeftPanelTabs from "#lib/shell/LeftPanelTabs.svelte";
	import { m } from "#lib/i18n/m.ts";

	const space = useSpace();
	/** The copy looked at: the docks are its own. The panes are the project's and stay when it changes. */
	let wt = $derived(space.worktree);
	let home = $derived(wt && ws.home(wt.id));
	let layout = $derived(home ? ws.doc.layouts[home] : undefined);
	let bottomId = $derived(home ? ws.doc.bottomGroup[home] : undefined);
	// The bottom dock's group exists whenever the dock is shown.
	$effect(() => {
		const id = home;
		if (docks.bottom && id) untrack(() => ws.bottomGroup(id));
	});
	// A plain folder is its files: show the explorer the first time it is the space on screen (not a mounted neighbour).
	$effect(() => {
		const id = wt?.id;
		if (id && wt?.plain && space.current) untrack(() => showExplorerOnce(id));
	});

	/** A terminal here was lost to a reboot or a crash and is still to be acted on. */
	let returned = $derived(!!home && ws.tabsIn(home).some((t) => !!t.pty && !!ws.ptys[t.pty]?.returned));
	/** No tab in the main pane tree (the bottom dock has its own group). */
	let empty = $derived(!!layout && leaves(layout).every((id) => !ws.group(id)?.order.length));
	/** A plain folder: the Changes panel has nothing to show, so it says why instead of failing on `git status`. */
	let folder = $derived(space.project?.kind === "folder");
</script>

{#snippet dockPanel(id: string, edge: "left" | "right")}
	{#if edge === "right"}<DockResizer side="left" {edge} />{/if}
	<div class="dock" style:width="{docks.leftSize}px">
		<LeftPanelTabs />
		<Contain
			where={docks.leftPanel === "explorer"
				? "Explorer"
				: docks.leftPanel === "search"
					? "Search"
					: "Source control"}
			identity={`${id}\0${docks.leftPanel}`}
			title={m.shell_workbench_this_panel_hit_an_error()}
			hint={m.shell_contain_default_hint()}
		>
			{#if docks.leftPanel === "explorer"}<Explorer
					worktreeId={id}
				/>{:else if docks.leftPanel === "search"}<SearchDock worktreeId={id} />{:else if folder}
				<div class="notgit" role="status">
					<b>{m.shell_workbench_not_a_git_repository()}</b>
					<span>{m.shell_workbench_this_folder_has_no_version()}</span>
				</div>
			{:else}<!-- Not the panel the app opens on: its chunk loads the first time it is shown. --><Lazy
					load={() => import("#lib/components/SourceControl.svelte")}
					props={{ worktreeId: id }}
				/>{/if}
		</Contain>
	</div>
	{#if edge === "left"}<DockResizer side="left" {edge} />{/if}
{/snippet}

<section class="body">
	{#if wt && home && layout}
		{#if prefs.value.project_panel.dock === "left" && docks.left && !docks.zoomed}
			{#key wt.id}{@render dockPanel(wt.id, "left")}{/key}
		{/if}
		{#key home}
			<div class="center">
				{#if returned}
					<Lazy
						load={() => import("#lib/components/terminal/ReturnedLine.svelte")}
						props={{ worktreeId: home }}
					/>
				{/if}
				<div class="tree" class:centered={docks.centered && !docks.zoomed}>
					{#if empty}
						<Lazy load={() => import("#lib/components/Welcome.svelte")} props={{ worktreeId: wt.id }} />
					{:else if docks.zoomed}
						<TabGroupView groupId={ws.focusedGroup(home)!.id} />
					{:else}
						<PaneTree {layout} worktreeId={home} />
					{/if}
				</div>
				{#if docks.bottom && !docks.zoomed && bottomId}
					<DockResizer side="bottom" />
					<div class="bottom" style:height="{docks.bottomSize}px">
						<TabGroupView groupId={bottomId} />
					</div>
				{/if}
			</div>
		{/key}
		{#key wt.id}
			{#if prefs.value.project_panel.dock === "right" && docks.left && !docks.zoomed}
				{@render dockPanel(wt.id, "right")}
			{/if}
			<RightDock zoomed={docks.zoomed} />
		{/key}
	{/if}
</section>

<style>
	.body {
		flex: 1;
		min-height: 0;
		display: flex;
	}
	.notgit {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 16px 14px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.notgit b {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	.center {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.tree {
		flex: 1;
		min-height: 0;
		display: flex;
	}
	/* Zed's centered layout: the panes keep a readable width on wide windows. */
	.tree.centered {
		width: 100%;
		max-width: 1200px;
		margin: 0 auto;
	}
	.bottom {
		flex: none;
		display: flex;
		min-height: 0;
	}
	.dock {
		flex: none;
		display: flex;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
</style>
