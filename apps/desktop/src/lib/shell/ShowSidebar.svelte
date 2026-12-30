<script lang="ts">
	/**
	 * The way back to a hidden sidebar: first in the header of every view while it is hidden. A dot on it says the crew
	 * waits for the person, which the sidebar's workspace switch says when it is on screen.
	 */
	import { IconButton } from "@codeatlasdev/ui";
	import { PanelLeftOpen } from "@lucide/svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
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
	{#if crewWaiting.count}
		<span
			class="waits"
			role="img"
			aria-label={m.shell_chrome_workspace_rail_crewmates_need_you({ count: crewWaiting.count })}
		></span>
	{/if}
{/if}

<style>
	.waits {
		flex: none;
		width: 7px;
		height: 7px;
		margin-left: -10px;
		align-self: flex-start;
		border-radius: 50%;
		background: var(--ca-semantic-warning);
	}
</style>
