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
	 *
	 * The whole menu lives on `<body>`. The kit draws the anchor of a point-menu as a `position: fixed` marker next to
	 * the menu, and the space pager (`will-change: transform`, `overflow: hidden`) would make x/y relative to the
	 * content card and have WebKit hide the menu altogether (#1438).
	 */
	import { DropdownMenu, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import { onBody } from "#lib/dom/onBody.ts";

	let { items }: { items: PointerMenuItem[] } = $props();

	let open = $state(false);
	let at = $state<{ x: number; y: number } | null>(null);

	/** Open the menu with its corner at viewport point (x, y). */
	export function openAt(x: number, y: number) {
		// A row half below the fold hands over its own middle, which is outside the window.
		at = { x: Math.min(x, window.innerWidth), y: Math.min(y, window.innerHeight) };
		open = true;
	}
</script>

<!-- The outer box stays where it is written: Svelte walks a component's own nodes, so the moved one is not one of them. -->
<div class="pointer-menu" style="display: contents">
	<div style="display: contents" use:onBody>
		<!-- The kit flips a menu up but not sideways: in the right half of the window it opens to the left of the point. -->
		<DropdownMenu
			bind:open
			anchor={at}
			align={at && at.x > window.innerWidth / 2 ? "end" : "start"}
			side="bottom"
			sideOffset={0}
		>
			{#each items as item, i (item.label)}
				{#if i > 0 && item.group !== items[i - 1].group}<DropdownMenuSeparator />{/if}
				<DropdownMenuItem variant={item.destructive ? "destructive" : "default"} onclick={item.run}>
					{item.label}
				</DropdownMenuItem>
			{/each}
		</DropdownMenu>
	</div>
</div>
