<script lang="ts">
	/** Says that the panes are zoomed or centered, and undoes it. */
	import { Button, IconButton } from "@codeatlasdev/ui";
	import Tip from "#lib/components/Tip.svelte";
	import { FoldHorizontal, Minimize2 } from "@lucide/svelte";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

{#if docks.zoomed}
	<Button variant="glass" size="sm" onclick={() => (docks.zoomed = false)}>
		{#snippet leading()}<Minimize2 size={12} />{/snippet}
		{m.shell_chrome_restore_panes()}
	</Button>
{:else if docks.centered}
	<Tip label={m.shell_chrome_leave_centered()} command="workspace::ToggleCenteredLayout">
		{#snippet child(props)}
			<IconButton
				{...props}
				variant="ghost"
				size="sm"
				aria-label={m.shell_chrome_leave_centered()}
				onclick={() => (docks.centered = false)}
			>
				<FoldHorizontal size={14} />
			</IconButton>
		{/snippet}
	</Tip>
{/if}
