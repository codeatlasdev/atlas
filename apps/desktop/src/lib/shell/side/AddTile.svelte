<script lang="ts">
	/**
	 * "Add" at the end of the strip above Settings, one part for both sidebars: a dashed square in a cell as wide as the
	 * items of the strip. Takes a trigger's props (a menu, a tooltip).
	 */
	import { Plus } from "@lucide/svelte";
	import type { HTMLButtonAttributes } from "svelte/elements";

	let {
		label,
		text = false,
		small = false,
		class: className = "",
		...rest
	}: {
		label: string;
		/** The label is also written under the square: the strip holds nothing else. */
		text?: boolean;
		/** Beside a title line, when the strip is folded. */
		small?: boolean;
	} & HTMLButtonAttributes = $props();
</script>

<button
	type="button"
	title={label}
	{...rest}
	class="side-add {className}"
	class:small
	data-side="add"
	aria-label={label}
>
	<span class="box"><Plus size={small ? 12 : 14} /></span>
	{#if text}<span class="text">{label}</span>{/if}
</button>

<style>
	.side-add {
		flex: none;
		display: grid;
		justify-items: center;
		gap: 2px;
		min-width: 48px;
		/* Level with the tiles beside it. */
		padding: 6px 1px 3px;
		border: 0;
		border-radius: 9px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.box {
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		box-sizing: border-box;
		border: 1px dashed var(--ca-outline-control);
		border-radius: 7px;
	}
	.text {
		font-size: 10px;
		line-height: 1.2;
	}
	.side-add:hover,
	.side-add:focus-visible {
		color: var(--ca-text-primary);
	}
	.side-add:hover .box {
		border-color: var(--ca-text-secondary);
		background: var(--ca-action-hover);
	}
	.side-add:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
	}
	.side-add.small {
		min-width: 22px;
		padding: 0;
	}
	.side-add[aria-disabled="true"] {
		opacity: 0.45;
	}
</style>
