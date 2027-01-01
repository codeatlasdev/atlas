<script lang="ts">
	/** Everything open in one project, its terminals and conversations, once each. */
	import { MessageSquarePlus } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { OpenRow } from "#lib/stores/openAgents.ts";
	import { startConversation } from "./copyActions.ts";
	import WorkItem from "./WorkItem.svelte";
	import { orderWork, twinNames } from "./work.ts";
	import "#lib/shell/side/side.css";

	let {
		rows,
		repoId,
		empty = false,
		root,
	}: {
		rows: OpenRow[];
		repoId: string;
		/** With nothing open, one line starts the first conversation. */
		empty?: boolean;
		/** The project whose folders these rows can go into. */
		root?: string | undefined;
	} = $props();

	/** The order on screen while the pointer is over the list. */
	let frozen = $state.raw<string[] | null>(null);
	const ordered = $derived(orderWork(rows, frozen));
	const twins = $derived(twinNames(rows));
</script>

{#if ordered.length}
	<div
		class="work-list"
		role="presentation"
		onpointerenter={() => (frozen = ordered.map((r) => r.tab.id))}
		onpointerleave={() => (frozen = null)}
	>
		{#each ordered as a (a.tab.id)}<WorkItem {a} twin={twins.has(a.name)} {root} />{/each}
	</div>
{:else if empty}
	<button class="start side-row" onclick={() => startConversation(repoId)}>
		<MessageSquarePlus size={13} aria-hidden="true" />
		<span>{m.sidebar_work_start()}</span>
	</button>
{/if}

<style>
	.work-list {
		display: flex;
		flex: none;
		flex-direction: column;
		gap: 1px;
	}
	.start {
		display: flex;
		flex: none;
		align-items: center;
		gap: 7px;
		min-height: 28px;
		margin-left: 14px;
		padding: 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	.start:hover {
		color: var(--ca-text-primary);
	}
</style>
