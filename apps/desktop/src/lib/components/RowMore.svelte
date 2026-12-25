<script lang="ts">
	/**
	 * The "…" menu of a row that is itself clickable (project head, worktree row). The kit's trigger keeps its click
	 * and its Enter / Space to itself, so opening the menu never selects the row (codeatlasdev/atlas#67).
	 */
	import { DropdownMenu } from "@codeatlasdev/ui";
	import type { Snippet } from "svelte";

	let {
		label,
		icon,
		children,
		class: className = "",
		el = $bindable(),
	}: {
		/** Accessible name of the button. */
		label: string;
		icon: Snippet;
		/** Menu items. */
		children: Snippet;
		class?: string;
		/** The button, for a row that opens its own menu from elsewhere (right-click clicks it). */
		el?: HTMLButtonElement;
	} = $props();
</script>

<DropdownMenu align="end">
	{#snippet triggerChild(props)}
		<button type="button" {...props} bind:this={el} class={className} aria-label={label}>
			{@render icon()}
		</button>
	{/snippet}
	{@render children()}
</DropdownMenu>
