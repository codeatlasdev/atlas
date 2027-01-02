<script lang="ts">
	/** Rows of kept things in their order: open ones as their tab, the rest as closed rows. */
	import WorkItem from "#lib/components/sidebar/WorkItem.svelte";
	import ClosedChat from "./ClosedChat.svelte";
	import type { Entry } from "./rows.ts";

	let { entries, twins, root }: { entries: Entry[]; twins: Set<string>; root: string } = $props();
</script>

{#each entries as e (e.key)}
	{#if "open" in e}
		<WorkItem a={e.open} twin={twins.has(e.open.name)} {root} />
	{:else}
		<ClosedChat chat={e.closed} {root} />
	{/if}
{/each}
