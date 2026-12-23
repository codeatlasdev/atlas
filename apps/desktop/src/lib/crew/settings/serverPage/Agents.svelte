<!--
  Agents and models of a crew server: which engines are signed in on it, the model that shortens long replies, and the
  custom provider of an engine. The sign-ins themselves are made on the server (`atlas crew agent login`).
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Switch, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import AccountsCard from "#lib/crew/accounts/AccountsCard.svelte";
	import PlanUsageGroup from "#lib/crew/plan/PlanUsageGroup.svelte";
	import ProviderCard from "#lib/crew/settings/ProviderCard.svelte";
	import {
		loadCrewSettings,
		saveCrewSettings,
		type CrewServerSettings,
	} from "#lib/crew/settings/crewSettings.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import type { AgentIntegration } from "#lib/stores/agentIntegration.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey, name }: { hostKey: string; name: string } = $props();

	let engines = $state<AgentIntegration[] | null>(null);
	let enginesError = $state("");
	let settings = $state<CrewServerSettings | null>(null);
	let saving = $state(false);

	onMount(() => {
		crew.getServerIntegrations(hostKey).then(
			(list) => (engines = list),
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
		{:else if engines.length === 0}
			<span class="state">{m.crew_server_page_engines_none()}</span>
		{:else}
			<ul class="engines">
				{#each engines as a (a.id)}
					<li class="state" class:ok={a.state === "ok"}>
						{a.state === "ok"
							? m.settings_agents_crew_agent_signed_in({ label: a.label })
							: m.settings_agents_crew_agent_signed_out({ label: a.label })}
					</li>
				{/each}
			</ul>
		{/if}
	</Row>
</Group>

<AccountsCard {hostKey} />

<PlanUsageGroup {hostKey} />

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

<style>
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
