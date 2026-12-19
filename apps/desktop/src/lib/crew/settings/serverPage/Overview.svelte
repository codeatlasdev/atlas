<!--
  Overview of a crew server: its status and version (with Update), the kill switch, and, apart, removing it from this
  computer. Removing stays available while the server does not answer: a dead server is the one people remove.
-->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { ServerUpdate } from "#lib/crew/access/serverUpdate.svelte.ts";
	import OwnerOnlyRow from "#lib/crew/join/OwnerOnlyRow.svelte";
	import ServerRow from "#lib/crew/settings/ServerRow.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		hostKey,
		name,
		update,
		ownerOnly = null,
	}: { hostKey: string; name: string; update: ServerUpdate; ownerOnly?: string | null } = $props();

	const online = $derived(crew.serverOk(hostKey));
	const paused = $derived(crew.isPaused(hostKey));
	// A device that joined with a code may not hold the scope that pauses: the row says why instead of failing on a click.
	const pauseReason = $derived(crew.scopeReason(hostKey, "act"));
	let pausing = $state(false);

	async function togglePause() {
		pausing = true;
		try {
			await (paused ? crew.resumeServer(hostKey) : crew.pauseServer(hostKey));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			pausing = false;
		}
	}

	async function remove() {
		const label = crewServerLabel(name);
		const ok = await confirmDialog(m.settings_agents_crew_remove_confirm({ name: label }), {
			confirmLabel: m.common_action_remove(),
			destructive: true,
		});
		if (!ok) return;
		try {
			await crew.removeServer(hostKey);
			toast.success(m.settings_agents_crew_removed({ name: label }));
			crewNav.closePanel();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

<Frozen frozen={!online} {ownerOnly}>
	<Group title={m.settings_registry_crew_server_group_status()}>
		<!-- A server joined with a code has no ssh: the version and its update are the owner's, and the row says so. -->
		{#if crew.isJoined(hostKey)}
			<OwnerOnlyRow {hostKey} {name} id="crew-server-version" />
		{:else}
			<ServerRow {hostKey} {name} {update} />
		{/if}
		<Row
			id="crew-paused"
			label={paused ? m.crew_workspace_sidebar_footer_paused() : m.settings_agents_crew_pause_label()}
			description={pauseReason ??
				(paused ? m.settings_agents_crew_pause_hint_paused() : m.settings_agents_crew_pause_hint_running())}
		>
			<Button
				size="sm"
				variant={paused ? "filled" : "ghost"}
				disabled={pausing || pauseReason !== null}
				onclick={() => void togglePause()}
			>
				{paused ? m.crew_server_page_resume_this() : m.crew_server_page_pause_this()}
			</Button>
		</Row>
	</Group>
</Frozen>

<Group title={m.settings_registry_crew_server_group_danger()}>
	<Row
		id="crew-remove"
		label={m.settings_agents_crew_remove_server()}
		description={m.settings_agents_crew_remove_hint()}
	>
		<Button size="sm" variant="ghost" tone="danger" onclick={() => void remove()}>
			{m.common_action_remove()}
		</Button>
	</Row>
</Group>
