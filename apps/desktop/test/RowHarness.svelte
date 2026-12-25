<script lang="ts">
	// Test host for a clickable row that carries a "…" menu, as ProjectHead / WorktreeRow / Explorer do.
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";

	/** Right-click on the row opens its menu through the `…` button, as ProjectHead does. */
	let button: HTMLButtonElement | undefined = $state();

	let { onactivate, onpick }: { onactivate: () => void; onpick: () => void } = $props();
</script>

<div
	class="row"
	role="button"
	tabindex="0"
	oncontextmenu={(e) => {
		e.preventDefault();
		if (!fromMenu(e)) button?.click();
	}}
	onclick={(e) => fromMenu(e) || onactivate()}
	onkeydown={(e) => e.key === "Enter" && !fromMenu(e) && onactivate()}
>
	<span class="name">row</span>
	<RowMore label="Menu" class="more" bind:el={button}>
		{#snippet icon()}…{/snippet}
		<DropdownMenuItem onclick={onpick}>Pick</DropdownMenuItem>
	</RowMore>
</div>
