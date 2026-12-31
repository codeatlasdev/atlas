<!--
  Notifications and digests of a crew server: a member's own quiet hours, whom an unanswered card goes to and the report it
  sends about what the crew did. A server too old to send digests says so.
-->
<script lang="ts">
	import DigestRow from "#lib/crew/settings/DigestRow.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";
	import QuietHoursRow from "#lib/crew/settings/serverPage/QuietHoursRow.svelte";
	import EscalationRow from "#lib/crew/settings/serverPage/EscalationRow.svelte";
	import Group from "#lib/settings/Group.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		hostKey,
		frozen,
		ownerOnly,
		partial,
	}: {
		hostKey: string;
		frozen: boolean;
		ownerOnly: string | null;
		/** The person is here for some projects: the rest of this section is about the whole server. */
		partial: boolean;
	} = $props();
</script>

{#if ownerOnly}
	<!-- A member's own: never "only the owner can change this". -->
	<Frozen {frozen}><QuietHoursRow {hostKey} /></Frozen>
{/if}

{#if !partial}
	<Frozen {frozen} {ownerOnly}>
		<Group title={m.crew_server_page_group_escalation()}>
			<EscalationRow {hostKey} />
		</Group>

		<Group title={m.settings_registry_crew_server_group_digests()}>
			<DigestRow {hostKey} />
		</Group>
	</Frozen>
{/if}
