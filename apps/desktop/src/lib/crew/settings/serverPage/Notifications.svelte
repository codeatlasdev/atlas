<!-- Notifications and digests of a crew server: the report it sends about what the crew did. A server too old to send digests says so. -->
<script lang="ts">
	import DigestRow from "#lib/crew/settings/DigestRow.svelte";
	import Group from "#lib/settings/Group.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey }: { hostKey: string } = $props();
</script>

<Group title={m.settings_registry_crew_server_group_digests()}>
	<DigestRow {hostKey} />
</Group>
