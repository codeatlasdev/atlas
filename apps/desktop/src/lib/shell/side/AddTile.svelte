<script lang="ts">
	/**
	 * "Add" at the end of the strip above Settings, the same in both sidebars: a dashed square in a cell as wide as the
	 * items of the strip. Takes a trigger's props (a menu, a tooltip).
	 */
	import { Plus } from "@lucide/svelte";
	import type { HTMLButtonAttributes } from "svelte/elements";

	let { label, class: className = "", ...rest }: { label: string } & HTMLButtonAttributes = $props();
</script>

<button type="button" title={label} {...rest} class="side-add {className}" data-side="add" aria-label={label}>
	<span class="box"><Plus size={14} /></span>
</button>

<style>
	.side-add {
		flex: none;
		display: grid;
		place-items: center;
		width: 48px;
		height: 32px;
		padding: 0;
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
		border: 1px dashed var(--ca-outline-subtle);
		border-radius: 7px;
	}
	.side-add:hover {
		color: var(--ca-text-primary);
	}
	.side-add:hover .box {
		border-color: var(--ca-text-secondary);
		background: var(--ca-action-hover);
	}
	.side-add:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
	}
	.side-add[aria-disabled="true"] {
		opacity: 0.45;
	}
</style>
