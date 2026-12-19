<!-- Integrations of a crew server: the GitHub App, the channels people reach the crew through (Telegram, the AG-UI endpoint) and the external tool servers its crewmates can call. -->
<script lang="ts">
	import AguiRows from "#lib/crew/settings/AguiRows.svelte";
	import CapabilityServersCard from "#lib/crew/settings/CapabilityServersCard.svelte";
	import GithubAppCard from "#lib/crew/settings/GithubAppCard.svelte";
	import TelegramRow from "#lib/crew/settings/TelegramRow.svelte";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import Group from "#lib/settings/Group.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, name }: { hostKey: string; name: string } = $props();
</script>

<GithubAppCard {hostKey} serverName={crewServerLabel(name)} />

<Group title={m.settings_registry_crew_server_group_channels()}>
	<TelegramRow {hostKey} />
	<AguiRows {hostKey} />
</Group>

<CapabilityServersCard {hostKey} />
