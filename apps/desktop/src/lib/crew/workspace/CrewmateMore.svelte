<script lang="ts">
	/**
	 * CrewmateMore: the "…" button of a crewmate with its menu (`CrewmateMenuItems`). A real button, reachable with
	 * Tab; Enter, Space and the arrows open the menu on its first item, Escape closes it and gives focus back to the
	 * button. With `shortcut`, Mod+. opens it from anywhere in the window (the sidebar's selected crewmate).
	 */
	import { Ellipsis } from "@lucide/svelte";
	import { DropdownMenu } from "@codeatlasdev/ui";
	import type { Crewmate } from "#lib/crew.ts";
	import CrewmateMenuItems from "#lib/crew/workspace/CrewmateMenuItems.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		hostKey,
		crewmate,
		shortcut = false,
		class: className = "",
		align = "end",
		folder,
	}: {
		hostKey: string;
		crewmate: Crewmate;
		/** Mod+. opens this menu (set on the one button of the selected crewmate). */
		shortcut?: boolean;
		class?: string;
		align?: "start" | "center" | "end";
		/** Where the row is listed in a project: the folders it can go into. */
		folder?: { root: string; item: string } | undefined;
	} = $props();

	let open = $state(false);
	let button = $state<HTMLButtonElement | null>(null);

	function onWindowKey(e: KeyboardEvent) {
		if (!shortcut || e.key !== "." || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
		// A hidden sidebar (the Board covers it) has no button to anchor the menu to.
		if (!button || button.getClientRects().length === 0) return;
		e.preventDefault();
		button.focus();
		open = true;
	}
</script>

<svelte:window onkeydown={onWindowKey} />

<DropdownMenu bind:open {align}>
	{#snippet triggerChild(props)}
		<button
			type="button"
			{...props}
			bind:this={button}
			class="crewmate-more {className}"
			aria-label={m.crew_workspace_crewmate_list_row_more_options_for_name({ name: crewmate.name })}
		>
			<Ellipsis size={14} aria-hidden="true" />
		</button>
	{/snippet}
	<CrewmateMenuItems {hostKey} {crewmate} {folder} />
</DropdownMenu>

<style>
	.crewmate-more {
		flex: none;
		width: 24px;
		height: 24px;
		border-radius: 6px;
		border: none;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.crewmate-more:hover,
	.crewmate-more[aria-expanded="true"] {
		background: var(--ca-outline-subtle);
		color: var(--ca-text-primary);
	}
	.crewmate-more:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
</style>
