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
	}: {
		/** Accessible name of the button. */
		label: string;
		icon: Snippet;
		/** Menu items. */
		children: Snippet;
		class?: string;
	} = $props();

	let open = $state(false);
	/** Where a right-click asked for the menu; null: it hangs from the "…". */
	let at = $state<{ x: number; y: number } | null>(null);

	/** The row was right-clicked: the menu opens under the pointer, as every other menu of the system does. */
	export function openAt(e: MouseEvent) {
		// Opened from the keyboard there is no pointer.
		at = e.clientX || e.clientY ? { x: e.clientX, y: e.clientY } : null;
		open = true;
	}
	const fromButton = () => (at = null);
</script>

<DropdownMenu bind:open anchor={at} align={at ? "start" : "end"}>
	{#snippet triggerChild(props)}
		<button
			type="button"
			{...props}
			class={className}
			aria-label={label}
			onpointerdowncapture={fromButton}
			onkeydowncapture={fromButton}
		>
			{@render icon()}
		</button>
	{/snippet}
	{@render children()}
</DropdownMenu>
