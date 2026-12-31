<!-- The "…" of one machine or host: the same button on every card. -->
<script lang="ts">
	import { Ellipsis } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import RowMore from "#lib/components/RowMore.svelte";

	let { label, children }: { label: string; children: Snippet } = $props();
</script>

<RowMore {label} class="machine-more" {children}>
	{#snippet icon()}<Ellipsis size={14} />{/snippet}
</RowMore>

<style>
	:global(.machine-more) {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	:global(.machine-more:hover) {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
</style>
