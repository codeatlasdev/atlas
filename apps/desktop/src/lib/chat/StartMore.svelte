<!-- Under the box of a chat nothing was said in: what the folder says, the last conversations and what the mode means. -->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { ShieldCheck } from "@lucide/svelte";
	import StartFacts, { type Fact } from "./StartFacts.svelte";

	let {
		facts,
		recent,
		rules,
	}: {
		facts?: Fact[] | undefined;
		/** The last conversations, to go on with one instead. */
		recent?: Snippet | undefined;
		/** What the permission mode in the box means, before the first message. */
		rules?: string | undefined;
	} = $props();
</script>

<div class="more">
	{#if rules}
		<p class="rules">
			<ShieldCheck size={13} aria-hidden="true" />
			<span>{rules}</span>
		</p>
	{/if}
	{#if facts?.length}
		<StartFacts {facts} />
	{/if}
	{@render recent?.()}
</div>

<style>
	.more {
		display: flex;
		flex: 1;
		flex-direction: column;
		align-items: center;
		gap: 16px;
		width: 100%;
		max-width: 776px;
		min-height: 0;
		box-sizing: border-box;
		margin: 0 auto;
		padding: 6px 20px 20px;
		overflow-y: auto;
	}
	/* As wide as the box they belong to. */
	.more > :global(ul),
	.more > :global(section) {
		max-width: 100%;
	}
	p {
		align-self: flex-start;
		margin: 0;
		padding: 0 12px;
		font-size: 12.5px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.rules {
		display: flex;
		align-items: flex-start;
		gap: 6px;
	}
	.rules :global(svg) {
		flex: none;
		margin-top: 3.5px;
	}
</style>
