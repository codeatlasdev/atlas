<!-- Placeholder owned by the Invites change (#1313): the invite dialog. People only needs its props; the real one replaces this file. -->
<script lang="ts">
	import { Dialog } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	let {
		open = $bindable(false),
		server,
		onCreated,
	}: { open: boolean; server: string; onCreated?: (invite: unknown) => void } = $props();
	void server;
	void onCreated;
</script>

<Dialog bind:open title={m.crew_people_invite_action()}></Dialog>
