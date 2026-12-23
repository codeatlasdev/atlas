<script lang="ts">
	/** Says that the panes are zoomed or centered, and undoes it. */
	import { Button } from "@codeatlasdev/ui";
	import { Minimize2 } from "@lucide/svelte";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

{#if docks.zoomed || docks.centered}
	<Button
		variant="glass"
		size="sm"
		onclick={() => (docks.zoomed ? (docks.zoomed = false) : (docks.centered = false))}
	>
		{#snippet leading()}<Minimize2 size={12} />{/snippet}
		{docks.zoomed ? m.shell_chrome_restore_panes() : m.shell_chrome_leave_centered()}
	</Button>
{/if}
