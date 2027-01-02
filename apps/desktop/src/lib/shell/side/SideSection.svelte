<script lang="ts">
	/** A section title that opens and closes what is under it. */
	import { ChevronRight } from "@lucide/svelte";
	import HeldSign from "./HeldSign.svelte";
	import type { Held } from "./held.ts";
	import "./side.css";

	let {
		label,
		count,
		open,
		held,
		ontoggle,
	}: {
		label: string;
		count?: number;
		open: boolean;
		/** What it keeps out of sight while closed. */
		held?: Held | undefined;
		ontoggle: () => void;
	} = $props();
</script>

<button
	class="side-title section"
	aria-expanded={open}
	data-holds={(!open && held?.current) || undefined}
	onclick={ontoggle}
>
	<ChevronRight size={11} class="chev {open ? 'open' : ''}" />
	<span class="label">{label}</span>
	<span class="end">
		{#if !open}<HeldSign {held} />{/if}
		{#if count !== undefined}<span class="side-count">{count}</span>{/if}
	</span>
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
	.section[data-holds] {
		background: color-mix(in oklab, var(--ca-brand-main) 9%, transparent);
		box-shadow: inset 2px 0 0 color-mix(in oklab, var(--ca-brand-main) 70%, transparent);
	}
	.end {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		margin-left: auto;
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
