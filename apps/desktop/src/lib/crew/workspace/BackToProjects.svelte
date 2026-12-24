<script lang="ts">
	/** The visible way out of the Crew workspace (the rail that also does it hides at the window's edge). */
	import { Button } from "@codeatlasdev/ui";
	import { ChevronLeft } from "@lucide/svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<Button variant="ghost" size="sm" onclick={() => (ws.appMode = "ide")}>
	{#snippet leading()}<ChevronLeft size={14} />{/snippet}
	{m.shell_chrome_back_to_projects()}
</Button>
