<script lang="ts">
	/** A section title that opens and closes what is under it. */
	import { ChevronRight } from "@lucide/svelte";
	import "./side.css";

	let {
		label,
		count,
		open,
		ontoggle,
	}: { label: string; count?: number; open: boolean; ontoggle: () => void } = $props();
</script>

<button class="side-title section" aria-expanded={open} onclick={ontoggle}>
	<ChevronRight size={11} class="chev {open ? 'open' : ''}" />
	<span class="label">{label}</span>
	{#if count !== undefined}<span class="side-count">{count}</span>{/if}
</button>

<style>
	.section {
		display: flex;
		flex: none;
		align-items: center;
		gap: 4px;
		width: 100%;
		height: 24px;
		margin-top: 10px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font-family: inherit;
		text-align: left;
	}
	.section:hover {
		color: var(--ca-text-primary);
	}
	.label {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.section :global(.chev) {
		flex: none;
		transition: transform var(--dur-fast) var(--ease);
	}
	.section :global(.chev.open) {
		transform: rotate(90deg);
	}
	@media (prefers-reduced-motion: reduce) {
		.section :global(.chev) {
			transition: none;
		}
	}
</style>
