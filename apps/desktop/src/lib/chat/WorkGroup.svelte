<!--
	Adjacent finished calls as one sentence with counts (T3). It opens in place to its calls; a failed call shows under
	the sentence whether it is open or not.
-->
<script lang="ts">
	import { ChevronRight, ListChecks } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import CallRow from "./CallRow.svelte";
	import type { ToolItem } from "./model.ts";
	import type { Count } from "./view.ts";
	import { sentence } from "./words.ts";

	let {
		id,
		calls,
		counts,
		failed,
		open,
		ontoggle,
	}: {
		id: string;
		calls: ToolItem[];
		counts: Count[];
		failed: ToolItem[];
		/** The opened rows of the transcript: they survive this row leaving the window. */
		open: ReadonlySet<string>;
		ontoggle: (key: string) => void;
	} = $props();

	const expanded = $derived(open.has(id));
</script>

<button type="button" class="line" aria-expanded={expanded} onclick={() => ontoggle(id)}>
	<span class="icon" aria-hidden="true"><ListChecks size={14} /></span>
	<span class="text">{sentence(counts)}</span>
	{#if failed.length}<span class="bad">{m.chat_failed_calls({ count: failed.length })}</span>{/if}
	<span class="chev" class:open={expanded} aria-hidden="true"><ChevronRight size={13} /></span>
</button>
{#if expanded || failed.length}
	<div class="calls">
		{#each expanded ? calls : failed as call (call.id)}
			<CallRow {call} open={open.has(`${id}/${call.id}`)} ontoggle={() => ontoggle(`${id}/${call.id}`)} />
		{/each}
	</div>
{/if}

<style>
	.line {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 3px 0;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.line:hover {
		color: var(--ca-text-primary);
	}
	.icon {
		flex: none;
		display: grid;
		place-items: center;
		width: 16px;
	}
	.text {
		min-width: 0;
	}
	.bad {
		flex: none;
		font-size: 12px;
		color: var(--ca-semantic-error);
	}
	.chev {
		position: relative;
		top: 0.375px;
		flex: none;
		display: grid;
		opacity: 0.6;
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open {
		transform: rotate(90deg);
	}
	.calls {
		margin-left: 7px;
		padding-left: 18px;
		border-left: 1px solid var(--ca-outline-subtle);
	}
</style>
