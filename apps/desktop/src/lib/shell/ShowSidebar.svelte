<script lang="ts">
	/** The way back to a hidden sidebar: first in the header of every view while it is hidden. */
	import { IconButton } from "@codeatlasdev/ui";
	import { PanelLeftOpen } from "@lucide/svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { docks, toggleSidebar } from "#lib/stores/docks.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

{#if !docks.sidebar}
	<Tip label={m.shell_chrome_show_sidebar()} command="shell::ToggleSidebar">
		{#snippet child(props)}
			<IconButton
				{...props}
				variant="ghost"
				size="sm"
				aria-label={m.shell_chrome_show_sidebar()}
				onclick={toggleSidebar}
			>
				<PanelLeftOpen size={15} />
			</IconButton>
		{/snippet}
	</Tip>
{/if}
