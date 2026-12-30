<script lang="ts">
	import Contain from "#lib/errors/Contain.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { pending } from "#lib/actions.svelte.ts";
	import NoProject from "./NoProject.svelte";
	import SpacePager from "./SpacePager.svelte";
	import { m } from "#lib/i18n/m.ts";

	let spaces = $derived(ws.view === "worktree" && !!store.current);

	// A terminal or editor that leaves the screen holds no keyboard: what is typed there would not be seen.
	let host = $state<HTMLDivElement>();
	$effect.pre(() => {
		const held = document.activeElement;
		if (!spaces && held instanceof HTMLElement && host?.contains(held)) held.blur();
	});
</script>

<!-- The pager stays mounted under the agents/dashboard view: coming back is a visibility flip, not a remount. -->
{#if store.current}<div class="host" bind:this={host} hidden={!spaces}><SpacePager /></div>{/if}
{#if ws.view === "file"}
	<Contain
		where="Light editor"
		title={m.shell_app_page_this_file_hit_an_error()}
		hint={m.shell_contain_default_hint()}
	>
		<!-- The light editor is a whole CodeMirror editor: its chunk loads when a loose file opens, not at startup. -->
		<Lazy load={() => import("#lib/components/LooseView.svelte")} props={{}} />
	</Contain>
{:else if ws.view !== "worktree"}
	<Contain
		where="Agents view"
		identity={ws.view}
		title={m.shell_app_page_this_view_hit_an_error()}
		hint={m.shell_contain_default_hint()}
	>
		<!-- Not on the first screen: the Agents and Dashboard chunk loads when one of them opens. -->
		<Lazy load={() => import("#lib/components/AgentsView.svelte")} props={{ mode: ws.view }} />
	</Contain>
{:else if !store.current}
	<NoProject />
{/if}
{#if !spaces}
	<LazyOpen when={!!pending.value} load={() => import("./ConfirmAction.svelte")} />
{/if}

<style>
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
