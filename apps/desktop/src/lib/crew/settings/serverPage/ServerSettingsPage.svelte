<!--
  A crew server's settings: a page of the Crew workspace, one server at a time. This file picks the server (a deep link
  or the footer menu names it), says when it is gone and starts the page over for each server (`{#key}`): nothing of
  server A is ever left on B's page. The page itself is `ServerPageBody.svelte`.
-->
<script lang="ts">
	import { ArrowLeft } from "@lucide/svelte";
	import Art from "#lib/art/Art.svelte";
	import { Button, EmptyState } from "@codeatlasdev/ui";
	import ServerPageBody from "#lib/crew/settings/serverPage/ServerPageBody.svelte";
	import type { CrewPanel } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { panel }: { panel: Extract<CrewPanel, { kind: "settings" }> } = $props();

	const server = $derived(crew.servers.find((h) => h.key === panel.hostKey && h.key !== ""));
</script>

{#if server}
	{#key server.key}
		<ServerPageBody {panel} />
	{/key}
{:else}
	<div class="gone">
		<EmptyState title={m.crew_server_page_gone_title()} description={m.crew_server_page_gone_hint()}>
			{#snippet art()}<Art scene="server-gone" />{/snippet}
			{#snippet actions()}
				<Button variant="outlined" onclick={() => crewNav.closePanel()}>
					{#snippet leading()}<ArrowLeft size={14} aria-hidden="true" />{/snippet}
					{m.common_action_back()}
				</Button>
			{/snippet}
		</EmptyState>
	</div>
{/if}

<style>
	.gone {
		flex: 1;
		display: grid;
		place-items: center;
		padding: 40px;
	}
</style>
