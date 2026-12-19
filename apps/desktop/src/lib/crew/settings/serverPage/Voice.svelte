<!-- Voice of a crew server: its speech engine and the crew-wide dictation switch. This computer's own dictation key is in App Settings. -->
<script lang="ts">
	import VoiceRows from "#lib/crew/settings/VoiceRows.svelte";
	import Group from "#lib/settings/Group.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey }: { hostKey: string } = $props();
</script>

<Group title={m.crew_voice_settings_title()}>
	<VoiceRows {hostKey} />
</Group>
