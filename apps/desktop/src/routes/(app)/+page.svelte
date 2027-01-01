<script lang="ts">
	import Contain from "#lib/errors/Contain.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { pending } from "#lib/actions.svelte.ts";
	import NoProject from "./NoProject.svelte";
	import SpacePager from "./SpacePager.svelte";
	import { m } from "#lib/i18n/m.ts";

	let spaces = $derived(ws.view === "worktree" && !!store.current);
	// A deep link or a search hit of Settings that names a server's page (`updates.openCrewServer`): CrewMain shows it.
	$effect(() => {
		if (updates.crewServer) ws.view = "crew";
	});

	// A terminal or editor that leaves the screen holds no keyboard: what is typed there would not be seen.
	let host = $state<HTMLDivElement>();
	$effect.pre(() => {
		const held = document.activeElement;
		if (!spaces && held instanceof HTMLElement && host?.contains(held)) held.blur();
	});
</script>

<!-- The pager stays mounted under every other view: coming back is a visibility flip, not a remount. -->
{#if store.current}<div class="host" bind:this={host} hidden={!spaces}><SpacePager /></div>{/if}
{#if ws.view !== "worktree"}
	<div class="page">
		<!-- Every page stands on the ground a project has; a native terminal in one shows through a hole in it. -->
		<div class="ground" aria-hidden="true"></div>
		{@render view()}
	</div>
{:else if !store.current}
	<NoProject />
{/if}
{#if !spaces}
	<LazyOpen when={!!pending.value} load={() => import("./ConfirmAction.svelte")} />
{/if}

{#snippet view()}
	{#if ws.view === "file"}
		<Contain
			where="Light editor"
			title={m.shell_app_page_this_file_hit_an_error()}
			hint={m.shell_contain_default_hint()}
		>
			<!-- The light editor is a whole CodeMirror editor: its chunk loads when a loose file opens, not at startup. -->
			<Lazy load={() => import("#lib/components/LooseView.svelte")} props={{}} />
		</Contain>
	{:else}
		<!-- Not on the first screen: each of these loads when it first opens. -->
		<Contain
			where="Main view"
			identity={ws.view}
			title={m.shell_app_page_this_view_hit_an_error()}
			hint={m.shell_contain_default_hint()}
		>
			{#if ws.view === "agents"}
				<Lazy load={() => import("#lib/components/AgentsView.svelte")} props={{}} />
			{:else if ws.view === "project"}
				<Lazy load={() => import("#lib/place/ProjectPage.svelte")} props={{}} />
			{:else if ws.view === "waiting"}
				<Lazy load={() => import("#lib/place/WaitingView.svelte")} props={{}} />
			{:else if ws.view === "channel"}
				<Lazy load={() => import("#lib/channels/ChannelView.svelte")} props={{}} />
			{:else if ws.view === "computers"}
				<Lazy load={() => import("#lib/place/ComputersPage.svelte")} props={{}} />
			{:else}
				<Lazy load={() => import("#lib/place/CrewMain.svelte")} props={{}} />
			{/if}
		</Contain>
	{/if}
{/snippet}

<style>
	.page {
		position: relative;
		isolation: isolate;
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	.host {
		display: flex;
		flex: 1;
		min-height: 0;
		min-width: 0;
	}
	.host[hidden] {
		display: none;
	}
</style>
