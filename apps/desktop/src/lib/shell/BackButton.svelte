<!--
  The way back to where the person came from, named: in the header of every view that is not the workbench (the
  workbench has its arrows in the breadcrumb). `fallback` is for a view that can also be the first one visited.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { ArrowLeft } from "@lucide/svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		fallback,
		beside,
	}: {
		fallback?: () => void;
		/** A name already written next to the button: it is not written twice (the tooltip still says it). */
		beside?: string;
	} = $props();

	const to = $derived(shell.target(-1));
	const name = $derived(
		!to
			? ""
			: to.page
				? to.page.name()
				: (store.projects.find((p) => p.id === ws.home(to.worktreeId))?.name ?? ""),
	);
	const label = $derived(name ? m.shell_chrome_crumbs_back_to({ place: name }) : m.common_action_back());
</script>

{#if to || fallback}
	<Tip {label} command="shell::Back">
		{#snippet child(props)}
			<Button
				{...props}
				class="back-to"
				size="sm"
				variant="ghost"
				tone="neutral"
				aria-label={label}
				onclick={() => (to ? shell.go(-1) : fallback?.())}
			>
				{#snippet leading()}<ArrowLeft size={14} aria-hidden="true" />{/snippet}
				{#if !name || name !== beside}<span class="back-name">{name || m.common_action_back()}</span>{/if}
			</Button>
		{/snippet}
	</Tip>
{/if}

<style>
	.back-name {
		display: block;
		max-width: 150px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
