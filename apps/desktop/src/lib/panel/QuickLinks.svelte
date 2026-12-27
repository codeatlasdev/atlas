<script lang="ts">
	import { Button, Kbd } from "@codeatlasdev/ui";
	import { ExternalLink } from "@lucide/svelte";
	import type { ServiceDef } from "#lib/api.ts";
	import { openService } from "#lib/actions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	/** The way into the app: one button per browser-openable service, the web one first and filled. */
	let {
		services,
		upNames,
	}: {
		services: ServiceDef[];
		/** Names of the services currently running. */
		upNames: Set<string>;
	} = $props();

	/** The rest stay one press away on their own rows. */
	const SHOWN = 4;
	let ordered = $derived(
		[...services].sort((a, b) => Number(b.kind === "web") - Number(a.kind === "web")).slice(0, SHOWN),
	);
</script>

<div class="quick">
	{#each ordered as q, i (q.name)}
		<Button
			size="sm"
			variant={i === 0 ? "filled" : "glass"}
			disabled={!upNames.has(q.name)}
			title={q.target?.url}
			onclick={() => openService(q)}
		>
			{#snippet leading()}<ExternalLink size={13} />{/snippet}
			{m.panel_status_open({ name: q.name })}
			{#snippet trailing()}{#if q.open_key}<Kbd>{q.open_key}</Kbd>{/if}{/snippet}
		</Button>
	{/each}
</div>

<style>
	.quick {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
</style>
