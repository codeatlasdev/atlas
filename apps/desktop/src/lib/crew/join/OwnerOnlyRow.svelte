<!-- Stands in for the install, update and browsers rows of a crew server this computer joined with a code: they run over
     SSH, which only the owner has, so the row says so (and names the server) instead of offering buttons that cannot work. -->
<script lang="ts">
	import Row from "#lib/settings/Row.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, name }: { hostKey: string; name: string } = $props();
</script>

<Row
	id="crew-owner-only-{hostKey}"
	label={m.crew_join_owner_only_label()}
	description={`${crew.ownerOnlyReason(hostKey) ?? ""} ${m.crew_join_access_note({ server: name })}`}
/>
