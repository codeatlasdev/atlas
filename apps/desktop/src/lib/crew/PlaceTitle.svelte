<!--
  The title of the Board and of Organization: whose they are, as a door back to it, then the view's name. One of a
  server or a project says so and offers the way to everything.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { ChevronRight, X } from "@lucide/svelte";
	import Tip from "#lib/components/Tip.svelte";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import ServerFace from "#lib/shell/side/ServerFace.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { children }: { children: Snippet } = $props();

	const scope = $derived(crewNav.scope);
	const name = $derived(crewNav.scopeName());

	function openPlace() {
		if (scope?.kind === "server") crewNav.openSettings({ hostKey: scope.key });
		else if (scope) {
			store.selected = scope.id;
			ws.view = "project";
		}
	}
</script>

{#if scope}
	<!-- The chip is the limit of what is shown: its name goes there, its × lifts it. -->
	<span class="chip">
		<button type="button" class="of" title={name} onclick={openPlace}>
			{#if scope.kind === "server"}<ServerFace id={scope.key} size={18} />{:else}<ProjectIcon
					id={scope.id}
					size={18}
				/>{/if}
			<span>{name}</span>
		</button>
		<Tip label={m.crew_workspace_scope_everything()} side="bottom">
			{#snippet child(props)}
				<button
					{...props}
					type="button"
					class="all"
					aria-label={m.crew_workspace_scope_everything()}
					onclick={() => (crewNav.scope = null)}
				>
					<X size={12} aria-hidden="true" />
				</button>
			{/snippet}
		</Tip>
	</span>
	<ChevronRight size={12} aria-hidden="true" />
{/if}
{@render children()}

<style>
	.chip {
		display: inline-flex;
		align-items: center;
		/* The face, a few letters and the ×: the view's title never lands on top of it. */
		min-width: 96px;
		overflow: hidden;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
	}
	.of,
	.all {
		display: inline-flex;
		align-items: center;
		height: 24px;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-secondary);
	}
	.of {
		gap: 6px;
		min-width: 0;
		padding: 0 4px 0 6px;
		font-size: 13px;
		font-weight: 500;
	}
	.all {
		flex: none;
		justify-content: center;
		width: 22px;
		padding: 0;
	}
	.of:hover,
	.all:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.of span {
		max-width: 180px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
