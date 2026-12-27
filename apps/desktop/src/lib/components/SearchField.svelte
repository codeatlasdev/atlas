<script lang="ts">
	/**
	 * Search box with a leading icon and an optional clear button (sidebar, settings, shortcuts). A native input in the
	 * app's field box, not the kit's TextField: the sidebar is on the first screen, and the component would ship with it.
	 */
	import { Search, X } from "@lucide/svelte";
	import type { HTMLInputAttributes } from "svelte/elements";

	let {
		value = $bindable(""),
		ref = $bindable(null),
		clearable = false,
		label,
		...rest
	}: {
		value?: string;
		ref?: HTMLInputElement | null;
		/** Show an ✕ that empties the field. */
		clearable?: boolean;
		/** Accessible name of the clear button. */
		label?: string;
	} & Omit<HTMLInputAttributes, "value"> = $props();
</script>

<label class="atlas-field search">
	<Search size={13} />
	<!-- The placeholder is not a name: a field with only one reads as unlabeled; an explicit aria-label wins. -->
	<input aria-label={rest.placeholder} bind:this={ref} bind:value {...rest} />
	{#if clearable && value}
		<button type="button" class="clear" aria-label={label ?? "Clear search"} onclick={() => (value = "")}>
			<X size={12} />
		</button>
	{/if}
</label>

<style>
	.search {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 6px;
		height: var(--ca-control-height-sm);
		padding: 0 8px;
		color: var(--ca-text-secondary);
	}
	.search input {
		flex: 1;
		min-width: 0;
		font: inherit;
		font-size: var(--ca-input-font-size);
		padding: 0;
		border: 0;
		background: none;
		color: var(--ca-text-primary);
	}
	.clear {
		display: inline-grid;
		place-items: center;
		width: 16px;
		height: 16px;
		border: 0;
		padding: 0;
		border-radius: 50%;
		background: none;
		color: var(--ca-text-secondary);
	}
	.clear:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
</style>
