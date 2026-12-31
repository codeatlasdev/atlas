<!-- What can be done with a saved SSH host, as entries of the menu of the machine it is. -->
<script lang="ts">
	import { DropdownMenuItem, DropdownMenuLabel } from "@codeatlasdev/ui";
	import { Cable, Monitor, Unplug } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { removeHost, testHost } from "./sshHosts.svelte.ts";

	/** `onuse`: add it as a computer; absent for one that already is. */
	let { alias, onuse }: { alias: string; onuse?: (alias: string) => void } = $props();
</script>

<DropdownMenuLabel>{alias}</DropdownMenuLabel>
<DropdownMenuItem onclick={() => void testHost(alias)}>
	{#snippet icon()}<Cable />{/snippet}
	{m.crew_settings_engine_section_test_connection()}
</DropdownMenuItem>
{#if onuse}
	<DropdownMenuItem onclick={() => onuse(alias)}>
		{#snippet icon()}<Monitor />{/snippet}
		{m.computers_ssh_add()}
	</DropdownMenuItem>
{/if}
<DropdownMenuItem variant="destructive" onclick={() => void removeHost(alias)}>
	{#snippet icon()}<Unplug />{/snippet}
	{m.computers_ssh_remove()}
</DropdownMenuItem>
