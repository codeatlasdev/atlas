<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Switch, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { hostCall } from "#lib/host.ts";
	import Group from "#lib/settings/Group.svelte";
	import PageHead from "#lib/settings/PageHead.svelte";
	import Row from "#lib/settings/Row.svelte";
	import AguiRows from "#lib/crew/settings/AguiRows.svelte";
	import BrowsersRow from "#lib/crew/settings/BrowsersRow.svelte";
	import DevicesBlock from "#lib/crew/settings/DevicesBlock.svelte";
	import ServerRow from "#lib/crew/settings/ServerRow.svelte";
	import ToolchainRow from "#lib/crew/settings/ToolchainRow.svelte";
	import OwnerOnlyRow from "#lib/crew/join/OwnerOnlyRow.svelte";
	import TelegramRow from "#lib/crew/settings/TelegramRow.svelte";
	import DigestRow from "#lib/crew/settings/DigestRow.svelte";
	import VoiceRows from "#lib/crew/settings/VoiceRows.svelte";
	import SoundRow from "#lib/crew/settings/SoundRow.svelte";
	import ResourcesRows from "#lib/crew/settings/ResourcesRows.svelte";
	import { DICTATION_STROKE } from "#lib/crew/voice/key.ts";
	import { dictationKey, setMode } from "#lib/crew/voice/mode.svelte.ts";
	import { crewLife } from "#lib/crew/life.svelte.ts";
	import type { KeyMode } from "#lib/crew/voice/dictation.svelte.ts";
	import { IS_MAC, label as keyLabel } from "#lib/keys.ts";
	import GithubAppCard from "#lib/crew/settings/GithubAppCard.svelte";
	import CapabilityServersCard from "#lib/crew/settings/CapabilityServersCard.svelte";
	import ProviderCard from "#lib/crew/settings/ProviderCard.svelte";
	import KnowledgeCard from "#lib/crew/settings/KnowledgeCard.svelte";
	import { formatBytes } from "#lib/viewers/kind.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import {
		loadCrewSettings,
		loadMemoryBudget,
		saveCrewSettings,
		type CrewServerSettings,
		type MemoryBudget,
	} from "#lib/crew/settings/crewSettings.ts";
	import { confirmFullBypass } from "#lib/crew/fullBypass.ts";
	import { modeLabel, needsRiskConfirmation, selectableModes } from "#lib/crew/permissionMode.ts";
	import type { CrewPolicy } from "#lib/crew/permissionMode.ts";
	import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import type { AgentIntegration } from "#lib/stores/agentIntegration.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";

	let hostIntegrations = $state<Record<string, AgentIntegration[]>>({});
	let crewSettings = $state<Record<string, CrewServerSettings>>({});
	let memoryBudget = $state<Record<string, MemoryBudget | null>>({});
	let crewSettingsSaving = $state<Record<string, boolean>>({});
	let pausing = $state<Record<string, boolean>>({});
	let addServer = $state("");
	let addName = $state("");
	let adding = $state(false);

	const remoteServers = $derived(crew.servers.filter((h) => h.key !== ""));

	async function loadHost(key: string) {
		const [intResult, crewResult, budgetResult] = await Promise.allSettled([
			crew.getServerIntegrations(key),
			loadCrewSettings(key),
			loadMemoryBudget(key),
		]);
		if (intResult.status === "fulfilled") {
			hostIntegrations = { ...hostIntegrations, [key]: intResult.value };
		}
		if (crewResult.status === "fulfilled") {
			crewSettings = { ...crewSettings, [key]: crewResult.value };
		}
		if (budgetResult.status === "fulfilled") {
			memoryBudget = { ...memoryBudget, [key]: budgetResult.value };
		}
	}

	onMount(() => {
		for (const h of remoteServers) {
			void loadHost(h.key).catch(() => {});
		}
	});

	async function doAddServer() {
		const target = addServer.trim();
		if (!target) return;
		adding = true;
		try {
			const name = addName.trim() || target.split("@").pop() || target;
			await crew.addServer(target, name);
			const key = `ssh:${target}`;
			await loadHost(key).catch(() => {});
			addServer = "";
			addName = "";
			toast.success(m.settings_agents_crew_added({ name }));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			adding = false;
		}
	}

	async function doRemoveServer(key: string, name: string) {
		if (
			!(await confirmDialog(m.settings_agents_crew_remove_confirm({ name }), {
				confirmLabel: m.common_action_remove(),
				destructive: true,
			}))
		)
			return;
		try {
			await crew.removeServer(key);
			toast.success(m.settings_agents_crew_removed({ name }));
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function togglePause(key: string, pause: boolean) {
		pausing = { ...pausing, [key]: true };
		try {
			await (pause ? crew.pauseServer(key) : crew.resumeServer(key));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			pausing = { ...pausing, [key]: false };
		}
	}

	/** Save a policy field; `false` when it was not saved (declined, or refused: a toast says why). */
	async function savePolicy(key: string, patch: Partial<CrewPolicy>): Promise<boolean> {
		// Full bypass as the default of new crewmates is the same trust as putting one in it: name the risk first.
		if (
			patch.default_approval &&
			needsRiskConfirmation(patch.default_approval) &&
			!(await confirmFullBypass())
		) {
			return false;
		}
		try {
			await crew.setPolicy(key, patch);
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		}
	}

	async function saveServerSettings(key: string, short_replies: boolean, short_replies_model: string) {
		crewSettingsSaving = { ...crewSettingsSaving, [key]: true };
		try {
			await saveCrewSettings(key, { short_replies, short_replies_model });
			crewSettings = { ...crewSettings, [key]: { short_replies, short_replies_model } };
		} catch (e) {
			toast.error(errText(e));
		} finally {
			crewSettingsSaving = { ...crewSettingsSaving, [key]: false };
		}
	}
</script>

<PageHead title={m.settings_agents_crew_title()} description={m.settings_agents_crew_description()} />

{#each remoteServers as h (h.key)}
	{@const online = crew.serverOk(h.key)}
	{@const integrations = hostIntegrations[h.key] ?? []}

	<Group title={h.name}>
		{#if crew.isJoined(h.key)}
			<OwnerOnlyRow hostKey={h.key} name={h.name} />
		{:else}
			<ServerRow hostKey={h.key} name={h.name} />
		{/if}

		<Row
			id="crew-paused-{h.key}"
			label={h.paused ? m.crew_workspace_sidebar_footer_paused() : m.settings_agents_crew_pause_label()}
			description={crew.scopeReason(h.key, "act") ??
				(h.paused ? m.settings_agents_crew_pause_hint_paused() : m.settings_agents_crew_pause_hint_running())}
		>
			<Button
				size="sm"
				variant={h.paused ? "filled" : "ghost"}
				disabled={!online || pausing[h.key] || crew.scopeReason(h.key, "act") !== null}
				onclick={() => void togglePause(h.key, !h.paused)}
			>
				{h.paused ? m.crew_workspace_pause_banner_resume() : m.crew_workspace_sidebar_footer_pause_all()}
			</Button>
		</Row>

		{#if integrations.length > 0}
			<Row id="crew-integrations-{h.key}" label={m.settings_agents_crew_agents()} stack>
				<div class="integrations">
					{#each integrations as a (a.id)}
						<span class="integration" class:ok={a.state === "ok"}>
							{a.state === "ok"
								? m.settings_agents_crew_agent_signed_in({ label: a.label })
								: m.settings_agents_crew_agent_signed_out({ label: a.label })}
						</span>
					{/each}
				</div>
			</Row>
		{/if}

		{@const cs = crewSettings[h.key]}
		{#if cs}
			<Row
				id="short-replies"
				label={m.crew_settings_behaviour_card_short_replies()}
				description={m.crew_settings_behaviour_card_summarize_long_replies_with_a()}
			>
				<div class="short-replies-form">
					<label class="sr-label">
						<input
							type="checkbox"
							checked={cs.short_replies}
							onchange={(e) =>
								void saveServerSettings(
									h.key,
									(e.currentTarget as HTMLInputElement).checked,
									cs.short_replies_model,
								)}
						/>
						{m.settings_agents_crew_enabled()}
					</label>
					{#if cs.short_replies}
						<input
							class="input"
							type="text"
							placeholder={m.settings_agents_crew_model_placeholder()}
							bind:value={cs.short_replies_model}
							onblur={() => void saveServerSettings(h.key, cs.short_replies, cs.short_replies_model)}
							aria-label={m.settings_agents_crew_summary_model()}
						/>
					{/if}
				</div>
			</Row>
		{/if}

		{@const budget = memoryBudget[h.key]}
		{#if budget}
			<Row
				id="crew-memory-budget-{h.key}"
				label={m.settings_agents_crew_memory_label()}
				description={budget.over
					? m.settings_agents_crew_memory_over()
					: m.settings_agents_crew_memory_hint()}
			>
				<span class="status" class:over={budget.over}>
					{budget.mem_total === null
						? m.settings_agents_crew_memory_sum_only({ sum: formatBytes(budget.caps_sum) })
						: m.settings_agents_crew_memory_sum({
								sum: formatBytes(budget.caps_sum),
								total: formatBytes(budget.mem_total),
							})}
				</span>
			</Row>
		{/if}

		{#if online}
			{@const policy = crew.policyOf(h.key)}
			<Row
				id="crew-default-mode-{h.key}"
				label={m.crew_permission_default_label()}
				description={m.crew_permission_default_hint()}
			>
				<select
					class="input mode-select"
					value={policy.default_approval}
					aria-label={m.crew_permission_default_label()}
					onchange={async (e) => {
						const select = e.currentTarget as HTMLSelectElement;
						const saved = await savePolicy(h.key, {
							default_approval: select.value as CrewPolicy["default_approval"],
						});
						// Declined or refused: the select goes back to the default the server still has.
						if (!saved) select.value = crew.policyOf(h.key).default_approval;
					}}
				>
					{#each selectableModes(policy) as mode (mode)}
						<option value={mode}>{modeLabel(mode)}</option>
					{/each}
				</select>
			</Row>
			<Row
				id="crew-allow-bypass-{h.key}"
				label={m.crew_permission_allow_bypass_label()}
				description={m.crew_permission_allow_bypass_hint()}
			>
				<Switch
					aria-label={m.crew_permission_allow_bypass_label()}
					checked={policy.allow_bypass}
					onchange={(v) => void savePolicy(h.key, { allow_bypass: v })}
				/>
			</Row>
			<Row
				id="crew-allow-full-bypass-{h.key}"
				label={m.fullbypass_allow_label()}
				description={m.fullbypass_allow_hint()}
			>
				<Switch
					aria-label={m.fullbypass_allow_label()}
					checked={policy.allow_full_bypass}
					onchange={(v) => void savePolicy(h.key, { allow_full_bypass: v })}
				/>
			</Row>
			{#if !crew.isJoined(h.key)}
				<BrowsersRow hostKey={h.key} />
				<ToolchainRow hostKey={h.key} />
			{/if}
			<TelegramRow hostKey={h.key} />
			<DigestRow hostKey={h.key} />
			<VoiceRows hostKey={h.key} />
			<ResourcesRows hostKey={h.key} />
			<AguiRows hostKey={h.key} />
		{/if}

		<Row
			id="crew-remove-{h.key}"
			label={m.settings_agents_crew_remove_server()}
			description={m.settings_agents_crew_remove_hint()}
		>
			<Button size="sm" variant="ghost" onclick={() => doRemoveServer(h.key, h.name)}>
				{m.common_action_remove()}
			</Button>
		</Row>
	</Group>

	<!-- Pairing and listing devices is the owner's (`mobile_*` is refused to a paired device). -->
	{#if !crew.isJoined(h.key)}
		<DevicesBlock hostKey={h.key} name={h.name} />
	{/if}

	{#if online}
		<CapabilityServersCard hostKey={h.key} />
		<GithubAppCard hostKey={h.key} serverName={h.name} />
		<ProviderCard hostKey={h.key} serverName={h.name} />
		<KnowledgeCard hostKey={h.key} />
	{/if}
{/each}

<Group title={m.settings_agents_crew_add_server()}>
	<Row
		id="crew-add"
		label={m.settings_agents_crew_target()}
		description={m.settings_agents_crew_target_description()}
		stack
	>
		<div class="add-form">
			<!-- i18n-ignore: an example user@host, not prose -->
			<input
				class="input"
				type="text"
				placeholder="atlas-crew@server"
				bind:value={addServer}
				onkeydown={(e) => e.key === "Enter" && void doAddServer()}
				aria-label={m.settings_agents_crew_target()}
			/>
			<input
				class="input"
				type="text"
				placeholder={m.settings_agents_crew_display_name_optional()}
				bind:value={addName}
				onkeydown={(e) => e.key === "Enter" && void doAddServer()}
				aria-label={m.settings_agents_crew_display_name()}
			/>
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
		<select
			class="input mode-select"
			value={dictationKey.mode}
			aria-label={m.crew_voice_key()}
			onchange={(e) => setMode((e.currentTarget as HTMLSelectElement).value as KeyMode)}
		>
			<option value="hold">{m.crew_voice_key_hold()}</option>
			<option value="tap">{m.crew_voice_key_tap()}</option>
		</select>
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
	.status {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.status.over {
		color: var(--ca-semantic-error);
	}
	.integrations {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.integration {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.integration.ok {
		color: var(--ca-text-primary);
	}
	.add-form {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
		align-items: center;
	}
	.input {
		flex: 1;
		min-width: 160px;
		height: 28px;
		padding: 0 8px;
		border-radius: 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base, transparent);
		color: var(--ca-text-primary);
		font-size: 12px;
		outline: none;
	}
	.input:focus {
		border-color: var(--ca-brand-main);
	}
	.input::placeholder {
		color: var(--ca-text-tertiary, var(--ca-text-secondary));
	}
	.mode-select {
		flex: none;
		min-width: 0;
	}
	.short-replies-form {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.sr-label {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-primary);
		cursor: pointer;
	}
</style>
