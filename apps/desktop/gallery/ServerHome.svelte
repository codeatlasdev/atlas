<script lang="ts">
	/** A server's page on the panel the workspace holds, as the app mounts it: a press that goes to a section goes there. */
	import ServerSettingsPage from "#lib/crew/settings/serverPage/ServerSettingsPage.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
</script>

{#if crewNav.panel?.kind === "settings"}<ServerSettingsPage panel={crewNav.panel} />{/if}
