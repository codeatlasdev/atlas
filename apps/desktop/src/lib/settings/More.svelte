<script lang="ts">
	/** Rare rows of a group behind one quiet disclosure. Native `details`: the rows stay in the page for search to open. */
	import { ChevronRight } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import { m } from "#lib/i18n/m.ts";

	let { label, children }: { label?: string; children: Snippet } = $props();
</script>

<details class="more">
	<summary><ChevronRight size={14} aria-hidden="true" />{label ?? m.settings_disclosure_more()}</summary>
	{@render children()}
</details>

<style>
	summary {
		display: flex;
		align-items: center;
		gap: 6px;
		min-height: 32px;
		padding: 0 12px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		list-style: none;
		cursor: pointer;
	}
	summary::-webkit-details-marker {
		display: none;
	}
	summary:hover {
		color: var(--ca-text-primary);
	}
	summary:focus-visible {
		outline: var(--ca-border-width-strong) solid var(--ca-edge-focus);
		outline-offset: -2px;
	}
	summary :global(svg) {
		flex: none;
		/* On the middle of the capitals, not of the line. */
		translate: 0 0.375px;
		transition: rotate var(--dur) var(--ease);
	}
	.more[open] summary :global(svg) {
		rotate: 90deg;
	}
	.more > :global(:not(summary)) {
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
</style>
