<script lang="ts">
	/** The corner beside the kit's anchored layers, as in the app: the bell's panel, a menu and a tooltip. */
	import { DropdownMenu, DropdownMenuItem, Popover, Tooltip } from "@codeatlasdev/ui";
	import CornerStack from "#lib/shell/CornerStack.svelte";
</script>

<CornerStack />
<Popover>
	{#snippet triggerChild(props)}
		<button {...props} class="popover">bell</button>
	{/snippet}
	<p>nothing needs you</p>
</Popover>
<DropdownMenu>
	{#snippet triggerChild(props)}
		<button {...props} class="menu">more</button>
	{/snippet}
	<DropdownMenuItem>Open</DropdownMenuItem>
</DropdownMenu>
<Tooltip content="Toggle the left dock" delay={0}>
	{#snippet triggerChild(props)}
		<button {...props} class="tooltip">dock</button>
	{/snippet}
</Tooltip>
