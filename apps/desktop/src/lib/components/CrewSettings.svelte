<script lang="ts">
	/**
	 * Settings > Atlas Crew: what belongs to THIS computer (the list of crew servers, adding one, the dictation key, the
	 * sounds, the celebrations, the tour). Nothing here writes to a server: each server's own settings are a page of the
	 * Crew workspace, one server at a time (`crew/settings/serverPage/`), which "Open settings" goes to. The dialog already
	 * titles the page "Atlas Crew": there is no second title here.
	 */
	import { Button, Select, Switch, TextField, toast } from "@codeatlasdev/ui";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { errText } from "#lib/api.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import SoundRow from "#lib/crew/settings/SoundRow.svelte";
	import { DICTATION_STROKE } from "#lib/crew/voice/key.ts";
	import { dictationKey, setMode } from "#lib/crew/voice/mode.svelte.ts";
	import { crewLife } from "#lib/crew/life.svelte.ts";
	import type { KeyMode } from "#lib/crew/voice/dictation.svelte.ts";
	import { IS_MAC, label as keyLabel } from "#lib/keys.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let addServer = $state("");
	let addName = $state("");
	let adding = $state(false);

	const remoteServers = $derived(crew.servers.filter((h) => h.key !== ""));

	const statusText = (h: (typeof remoteServers)[number]) => {
		const c = crew.connOf(h);
		const state =
			c === "ok"
				? m.settings_agents_crew_status_online()
				: c === "updating"
					? m.crew_workspace_sidebar_footer_server_updating()
					: c === "unreachable"
						? m.crew_workspace_sidebar_footer_server_unreachable()
						: m.crew_workspace_sidebar_footer_server_connecting();
		return h.paused ? `${state} · ${m.crew_workspace_sidebar_footer_paused()}` : state;
	};

	async function doAddServer() {
		const target = addServer.trim();
		if (!target) return;
		adding = true;
		try {
			const name = addName.trim() || target.split("@").pop() || target;
			await crew.addServer(target, name);
			addServer = "";
			addName = "";
			marked("added").success(m.settings_agents_crew_added({ name }));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			adding = false;
		}
	}
</script>

<div data-setting="crew-servers">
	<Group title={m.settings_registry_crew_group_crew_servers()} description={m.crew_settings_servers_hint()}>
		{#each remoteServers as h (h.key)}
			<Row label={crewServerLabel(h.name)} description={statusText(h)}>
				<Button
					size="sm"
					variant="outlined"
					onclick={() => updates.openCrewServer({ hostKey: h.key })}
					aria-label={m.crew_settings_servers_open_named({ name: crewServerLabel(h.name) })}
				>
					{m.crew_settings_servers_open()}
				</Button>
			</Row>
		{:else}
			<Row label={m.crew_settings_servers_none()} description={m.settings_agents_crew_description()} />
		{/each}
	</Group>
</div>

<Group title={m.settings_agents_crew_add_server()}>
	<Row
		id="crew-add"
		label={m.settings_agents_crew_target()}
		description={m.settings_agents_crew_target_description()}
		stack
	>
		<div class="add-form">
			<!-- i18n-ignore: an example user@host, not prose -->
			<div class="field">
				<TextField
					label={m.settings_agents_crew_target()}
					hideLabel
					placeholder="atlas-crew@server"
					bind:value={addServer}
					onkeydown={(e) => e.key === "Enter" && void doAddServer()}
				/>
			</div>
			<div class="field">
				<TextField
					label={m.settings_agents_crew_display_name()}
					hideLabel
					placeholder={m.settings_agents_crew_display_name_optional()}
					bind:value={addName}
					onkeydown={(e) => e.key === "Enter" && void doAddServer()}
				/>
			</div>
			<Button size="sm" onclick={doAddServer} disabled={adding || !addServer.trim()}>
				{adding ? m.settings_agents_crew_adding() : m.common_action_add()}
			</Button>
		</div>
	</Row>
</Group>

<!-- i18n-ignore: a product name -->
<Group title="GitHub">
	<Row
		id="crew-github"
		label={m.crew_github_app_simple_title()}
		description={m.crew_github_app_simple_description()}
	>
		<Button
			size="sm"
			variant="ghost"
			onclick={() => {
				updates.open = false;
			}}
		>
			{m.settings_agents_crew_open_workspace()}
		</Button>
	</Row>
</Group>

<Group title={m.crew_voice_settings_title()}>
	<Row
		id="crew-dictation-key"
		label={m.crew_voice_key()}
		description={m.crew_voice_key_hint({ shortcut: keyLabel(DICTATION_STROKE, IS_MAC) })}
	>
		<div class="key-select">
			<Select
				size="sm"
				aria-label={m.crew_voice_key()}
				value={dictationKey.mode}
				options={[
					{ value: "hold", label: m.crew_voice_key_hold() },
					{ value: "tap", label: m.crew_voice_key_tap() },
				]}
				onchange={(v) => setMode(v as KeyMode)}
			/>
		</div>
	</Row>
</Group>

<Group title={m.crew_settings_celebrations_title()}>
	<Row
		id="crew-celebrations"
		label={m.crew_settings_celebrations_label()}
		description={m.crew_settings_celebrations_hint()}
	>
		<Switch
			aria-label={m.crew_settings_celebrations_label()}
			checked={crewLife.celebrations}
			onchange={(v) => crewLife.setCelebrations(v)}
		/>
	</Row>
</Group>

<Group title={m.crew_settings_sounds()}>
	<SoundRow />
</Group>

<Group title={m.settings_agents_crew_onboarding()}>
	<Row
		id="crew-onboarding"
		label={m.settings_agents_crew_replay_onboarding()}
		description={m.settings_agents_crew_replay_description()}
	>
		<Button
			size="sm"
			variant="ghost"
			onclick={() => {
				updates.open = false;
				replayCrewOnboarding();
			}}
		>
			{m.settings_agents_crew_replay()}
		</Button>
	</Row>
</Group>

<style>
	.add-form {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
		align-items: center;
	}
	.field {
		flex: 1 1 180px;
		min-width: 160px;
	}
	.key-select {
		width: 200px;
	}
</style>
