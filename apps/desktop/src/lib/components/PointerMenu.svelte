<script lang="ts" module>
	export interface PointerMenuItem {
		label: string;
		destructive?: boolean;
		/** A separator is drawn before this item when its group differs from the previous item's. */
		group?: number;
		run: () => void;
	}
</script>

<script lang="ts">
	/**
	 * A kit DropdownMenu opened at a point (right-click, Shift+F10, the `…` button) instead of under its own trigger:
	 * the kit's `anchor` prop positions it at a viewport point, and `openAt` sets that point and opens it (a second
	 * call while it is open moves the menu). One menu per list, so the `…` button and the context menu share the same items.
	 */
	import { DropdownMenu, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";

	let { items }: { items: PointerMenuItem[] } = $props();

	let open = $state(false);
	let at = $state<{ x: number; y: number } | null>(null);

	/** Open the menu with its corner at viewport point (x, y). */
	export function openAt(x: number, y: number) {
		at = { x, y };
		open = true;
	}
</script>

<DropdownMenu bind:open anchor={at} align="start" side="bottom" sideOffset={0}>
	{#each items as item, i (item.label)}
		{#if i > 0 && item.group !== items[i - 1].group}<DropdownMenuSeparator />{/if}
		<DropdownMenuItem variant={item.destructive ? "destructive" : "default"} onclick={item.run}>
			{item.label}
		</DropdownMenuItem>
	{/each}
</DropdownMenu>
