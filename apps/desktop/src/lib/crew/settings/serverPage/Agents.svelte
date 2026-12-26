<!--
  Agents and models of a crew server: which engines are signed in on it, the model that shortens long replies, and the
  custom provider of an engine. The sign-ins themselves are made on the server (`atlas crew agent login`).
-->
<script lang="ts">
	import { dedupeBy } from "#lib/dedupe.ts";
	import { onMount } from "svelte";
	import { Switch, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { route } from "#lib/crew/accounts/accounts.ts";
	import AccountsCard from "#lib/crew/accounts/AccountsCard.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";
	import { hostCall } from "#lib/host.ts";
	import PlanUsageGroup from "#lib/crew/plan/PlanUsageGroup.svelte";
	import ProviderCard from "#lib/crew/settings/ProviderCard.svelte";
	import {
		loadCrewSettings,
		saveCrewSettings,
		type CrewServerSettings,
	} from "#lib/crew/settings/crewSettings.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";

	// `frozen`: the server does not answer. `ownerOnly`: why only the owner changes this server's settings; the plan is read
	// by everyone, so its group stands outside that lock and turns off only its own rule.
	let {
		hostKey,
		name,
		frozen = false,
		ownerOnly = null,
	}: { hostKey: string; name: string; frozen?: boolean; ownerOnly?: string | null } = $props();

	/** What each installed engine's own status command says (`crew_engine_status`). */
	let engines = $state<{ engine: string; state: string }[] | null>(null);
	/** Crewmates run as their own Linux users here: each one has a sign-in of its own, the server has none to report. */
	let isolated = $state(false);
	let enginesError = $state("");
	let settings = $state<CrewServerSettings | null>(null);
	let saving = $state(false);

	onMount(() => {
		hostCall<{ engines?: { engine: string; state: string }[]; isolated?: boolean }>("crew_engine_status", {
			...route(hostKey),
			refresh: true,
		}).then(
			(r) => {
				isolated = r.isolated === true;
				engines = dedupeBy(r.engines ?? [], (e) => e.engine).filter((e) => e.state !== "not_installed");
			},
			(e) => (enginesError = errText(e)),
		);
		loadCrewSettings(hostKey).then(
			(s) => (settings = s),
			(e) => toast.error(errText(e)),
		);
	});

	async function save(next: CrewServerSettings) {
		saving = true;
		try {
			await saveCrewSettings(hostKey, next);
			settings = next;
		} catch (e) {
			toast.error(errText(e));
		} finally {
			saving = false;
		}
	}
</script>

<div class="sections">
	<Frozen {frozen} {ownerOnly}>
		<Group title={m.settings_registry_crew_server_group_engines()}>
			<Row
				id="crew-engines"
				label={m.settings_agents_crew_agents()}
				description={m.settings_registry_crew_server_engines_description()}
				stack
			>
				{#if enginesError}
					<span class="state bad" role="alert">
						{m.crew_server_page_engines_failed({ reason: enginesError })}
					</span>
				{:else if !engines}
					<span class="state">{m.crew_settings_browsers_row_checking()}</span>
				{:else if isolated}
					<span class="state">{m.crew_accounts_isolated_hint()}</span>
				{:else if engines.length === 0}
					<span class="state">{m.crew_server_page_engines_none()}</span>
				{:else}
					<ul class="engines">
						{#each engines as e (e.engine)}
							{@const label = builtinAgent(e.engine)?.label ?? e.engine}
							<li class="state" class:ok={e.state === "signed_in"}>
								{e.state === "signed_in"
									? m.settings_agents_crew_agent_signed_in({ label })
									: e.state === "needs_signin"
										? m.settings_agents_crew_agent_signed_out({ label })
										: m.settings_agents_crew_agent_unchecked({ label })}
							</li>
						{/each}
					</ul>
				{/if}
			</Row>
		</Group>

		<AccountsCard {hostKey} />
	</Frozen>

	<Frozen {frozen}>
		<PlanUsageGroup {hostKey} {ownerOnly} />
	</Frozen>

	<Frozen {frozen} {ownerOnly}>
		<Group title={m.crew_settings_behaviour_card_short_replies()}>
			<Row
				id="short-replies"
				label={m.crew_settings_behaviour_card_short_replies()}
				description={m.crew_settings_behaviour_card_summarize_long_replies_with_a()}
				stack
			>
				{#if settings}
					{@const current = settings}
					<div class="short">
						<Switch
							label={m.settings_agents_crew_enabled()}
							checked={current.short_replies}
							disabled={saving}
							onchange={(v) => void save({ ...current, short_replies: v })}
						/>
						{#if current.short_replies}
							<TextField
								width="full"
								label={m.settings_agents_crew_summary_model()}
								placeholder={m.settings_agents_crew_model_placeholder()}
								value={current.short_replies_model}
								onchange={(v) => void save({ ...current, short_replies_model: v.trim() })}
							/>
						{/if}
					</div>
				{:else}
					<span class="state">{m.crew_settings_browsers_row_checking()}</span>
				{/if}
			</Row>
		</Group>

		<ProviderCard {hostKey} serverName={crewServerLabel(name)} />
	</Frozen>
</div>

<style>
	.sections {
		display: flex;
		flex-direction: column;
		gap: 22px;
		min-width: 0;
	}
	.state {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.state.ok {
		color: var(--ca-text-primary);
	}
	.state.bad {
		color: var(--ca-semantic-error);
	}
	.engines {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.short {
		display: flex;
		flex-direction: column;
		gap: 12px;
		width: 100%;
	}
</style>
