<script lang="ts">
	/** The main places of a workspace, held apart from the people or projects listed under them by one gap. */
	import type { Snippet } from "svelte";

	let { children }: { children: Snippet } = $props();
</script>

<nav class="side-places">{@render children()}</nav>

<style>
	.side-places {
		flex: none;
		display: flex;
		flex-direction: column;
		gap: 1px;
		margin-bottom: 6px;
		padding-bottom: 6px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
</style>
