<!-- The offer to turn on the hooks of one agent: a suggestion of the corner, loaded when there is one to make. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import type { AgentIntegration } from "#lib/stores/agentIntegration.ts";
	import CornerNotice from "./CornerNotice.svelte";

	let { offer, ondismiss }: { offer: AgentIntegration; ondismiss: () => void } = $props();
</script>

{#snippet act()}
	<Button size="sm" variant="ghost" onclick={ondismiss}>{m.shell_space_view_integration_not_now()}</Button>
	<Button size="sm" onclick={() => agents.enableIntegration(offer.id)}>
		{m.shell_space_view_integration_enable()}
	</Button>
{/snippet}
<CornerNotice
	id="integration:{offer.id}"
	kind="suggestion"
	tone="info"
	title={m.shell_space_view_integration_title({ label: offer.label })}
	body={m.shell_space_view_integration_body({ label: offer.label })}
	actions={act}
	mark={{ agent: offer.id }}
	pair
	{ondismiss}
/>
