<script lang="ts">
	/**
	 * "New" at the end of the strip above Settings: a tile like the others (same box, same centre line, a word under it)
	 * with a surface of its own. Takes a trigger's props (a menu, a tooltip).
	 */
	import { Plus } from "@lucide/svelte";
	import type { HTMLButtonAttributes } from "svelte/elements";

	let {
		label,
		word,
		small = false,
		class: className = "",
		...rest
	}: {
		/** What it does, in full. */
		label: string;
		/** Written under the box. */
		word: string;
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
	aria-label={small || word === label ? label : `${word}, ${label}`}
>
	<span class="box"><Plus size={small ? 12 : 14} /></span>
	{#if !small}<span class="text">{word}</span>{/if}
</button>

<style>
	/* The measures of a tile of the strip (`.space`): the box and the word sit on the same lines as theirs. */
	.side-add {
		flex: none;
		display: grid;
		justify-items: center;
		align-content: start;
		gap: 5px;
		min-width: 48px;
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
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 7px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.text {
		white-space: nowrap;
		font-size: 10px;
		line-height: 1.2;
	}
	.side-add:is(:hover, :focus-visible, [aria-expanded="true"]) {
		color: var(--ca-text-primary);
	}
	.side-add:is(:hover, :focus-visible, [aria-expanded="true"]) .box {
		border-color: var(--ca-brand-main);
		background: color-mix(in oklab, var(--ca-brand-main) 18%, transparent);
		color: var(--ca-brand-main);
	}
	.side-add:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
	}
	@media (prefers-reduced-motion: no-preference) {
		.box {
			transition:
				transform 120ms var(--ease),
				background 120ms var(--ease);
		}
		.side-add:active .box {
			transform: scale(0.9);
		}
	}
	.side-add.small {
		min-width: 22px;
		padding: 0;
	}
	.side-add[aria-disabled="true"] {
		opacity: 0.45;
	}
</style>
