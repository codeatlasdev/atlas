<!--
  Engine, in a crewmate's settings: the remote AG-UI agent it can run on. Which engine it runs and its model are chosen
  on its profile; an own API gateway is the config of an engine on the whole server, so it lives in that server's settings.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { Globe } from "@lucide/svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import AguiEngineCard from "#lib/crew/settings/AguiEngineCard.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, agentLabel }: { crewmate: Crewmate; agentLabel: string } = $props();

	const serverName = $derived(crew.selected?.hostName ?? "");
</script>

<AguiEngineCard {crewmate} />

<section class="card">
	<div class="card-head">
		<span class="row-label">
			<Globe size={13} aria-hidden="true" />
			{m.crew_settings_engine_section_custom_provider()}
		</span>
		<Button
			size="sm"
			variant="ghost"
			onclick={() =>
				crewNav.openSettings({ hostKey: crew.selected?.hostKey, section: "agents", item: "crew-provider" })}
		>
			{m.crew_settings_engine_section_open_server_settings()}
		</Button>
	</div>
	<p class="row-hint">
		{m.crew_settings_engine_section_provider_is_per_server({ engine: agentLabel, server: serverName })}
	</p>
</section>
