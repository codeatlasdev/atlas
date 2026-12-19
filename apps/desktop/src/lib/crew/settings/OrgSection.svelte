<!--
	Organization (#698): where this crewmate sits. Its team (a team of its group), who it reports to (a crewmate of the
	same group) and its charter. Structure grants nothing: the text says so, and the one button that lets a manager hand
	work to its reports (or a report to its manager) is an explicit step the owner takes. The team's policy is shown
	read-only: it applies on top of this crewmate's own.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { toast } from "@codeatlasdev/ui";
	import SavedSelect from "#lib/settings/SavedSelect.svelte";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import {
		MAX_ESCALATION,
		MAX_MISSION,
		charterOf,
		teamHasBudget,
		type DelegationDirection,
		type TeamPolicyView,
	} from "#lib/crew/org.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import * as orgActions from "#lib/crew/org/orgActions.ts";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const server = $derived(crew.servers.find((s) => s.key === hostKey));
	const group = $derived(server?.groups?.find((g) => g.id === crewmate.group));
	const teams = $derived(group?.teams ?? []);
	/** The crewmates it may report to: those of its own group, or of the default group when it is in none. */
	const managers = $derived(
		(server?.crewmates ?? []).filter((c) => c.id !== crewmate.id && c.group === crewmate.group),
	);
	const reports = $derived((server?.crewmates ?? []).filter((c) => c.org?.reports_to === crewmate.id));
	const manager = $derived(managers.find((c) => c.id === crewmate.org?.reports_to));

	let mission = $state("");
	let owns = $state("");
	let escalation = $state("");
	let busy = $state(false);
	let teamPolicy = $state<TeamPolicyView | undefined>();

	function fromCrewmate() {
		const c = crewmate.org?.charter;
		mission = c?.mission ?? "";
		owns = (c?.owns ?? []).join("\n");
		escalation = c?.escalation ?? "";
	}

	async function loadTeamPolicy() {
		try {
			teamPolicy = crewmate.org?.team ? await orgActions.teamPolicyOf(hostKey, crewmate.id) : undefined;
		} catch {
			teamPolicy = undefined;
		}
	}

	onMount(() => {
		fromCrewmate();
		void loadTeamPolicy();
	});

	/** Whether the work was done: a refused change puts its select back on the saved value. */
	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		} finally {
			busy = false;
		}
	}

	const setTeam = (team: string) =>
		run(async () => {
			await orgActions.setCrewmateOrg(hostKey, crewmate.id, { team: team || null });
			await loadTeamPolicy();
		});
	const setManager = (id: string) =>
		run(() => orgActions.setCrewmateOrg(hostKey, crewmate.id, { reports_to: id || null }));
	const saveCharter = () =>
		run(() =>
			orgActions.setCrewmateOrg(hostKey, crewmate.id, { charter: charterOf(mission, owns, escalation) }),
		);
	const allow = (to: DelegationDirection) =>
		run(async () => {
			const written = await orgActions.allowDelegation(hostKey, crewmate.id, to);
			toast.success(
				written.length > 0 ? m.crew_org_settings_allowed() : m.crew_org_settings_allowed_already(),
			);
		});

	const charterDirty = $derived(
		JSON.stringify(charterOf(mission, owns, escalation)) !==
			JSON.stringify(
				crewmate.org?.charter
					? charterOf(
							crewmate.org.charter.mission ?? "",
							crewmate.org.charter.owns.join("\n"),
							crewmate.org.charter.escalation ?? "",
						)
					: null,
			),
	);
	const effectText = (effect: string) =>
		effect === "deny"
			? m.crew_org_effect_deny()
			: effect === "allow"
				? m.crew_org_effect_allow()
				: m.crew_org_effect_hold();
</script>

{#if !server?.orgCap}
	<p class="row-hint">{m.crew_org_older_server()}</p>
{:else}
	<section class="card rows">
		<div class="row">
			<div class="row-text">
				<span class="row-label">{m.crew_org_settings_team()}</span>
				{#if crewmate.group === undefined}
					<span class="row-hint">{m.crew_org_settings_no_group_hint()}</span>
				{:else if teams.length === 0}
					<span class="row-hint">{m.crew_org_settings_no_teams_hint({ group: group?.name ?? "" })}</span>
				{/if}
			</div>
			<SavedSelect
				size="sm"
				width="200px"
				aria-label={m.crew_org_settings_team()}
				value={crewmate.org?.team ?? ""}
				disabled={busy || teams.length === 0}
				options={[
					{ value: "", label: m.crew_org_no_team() },
					...teams.map((t) => ({ value: t.id, label: t.name })),
				]}
				save={setTeam}
			/>
		</div>
		<div class="row">
			<div class="row-text">
				<span class="row-label">{m.crew_org_settings_reports_to()}</span>
				<span class="row-hint">{m.crew_org_settings_reports_hint()}</span>
			</div>
			<SavedSelect
				size="sm"
				width="200px"
				aria-label={m.crew_org_settings_reports_to()}
				value={crewmate.org?.reports_to ?? ""}
				disabled={busy}
				options={[
					{ value: "", label: m.crew_org_settings_nobody() },
					...managers.map((c) => ({ value: c.id, label: c.name })),
				]}
				save={setManager}
			/>
		</div>
		{#if manager || reports.length > 0}
			<div class="row">
				<div class="row-text">
					<span class="row-label">{m.crew_org_settings_delegation()}</span>
					<span class="row-hint">{m.crew_org_settings_delegation_hint()}</span>
				</div>
				<div class="buttons">
					{#if reports.length > 0}
						<button class="btn" disabled={busy} onclick={() => void allow("reports")}>
							{m.crew_org_settings_delegate_down({ name: crewmate.name })}
						</button>
					{/if}
					{#if manager}
						<button class="btn" disabled={busy} onclick={() => void allow("manager")}>
							{m.crew_org_settings_delegate_up({ name: crewmate.name, manager: manager.name })}
						</button>
					{/if}
				</div>
			</div>
		{/if}
	</section>

	<section class="card">
		<span class="row-label">{m.crew_org_charter()}</span>
		<p class="row-hint">{m.crew_org_charter_hint()}</p>
		<label class="field">
			<span class="row-hint">{m.crew_org_charter_mission()}</span>
			<textarea class="field-textarea" rows="2" maxlength={MAX_MISSION} bind:value={mission}></textarea>
		</label>
		<label class="field">
			<span class="row-hint">{m.crew_org_charter_owns()}</span>
			<textarea
				class="field-textarea"
				rows="3"
				spellcheck="false"
				placeholder={"apps/mobile/**"}
				bind:value={owns}></textarea>
		</label>
		<label class="field">
			<span class="row-hint">{m.crew_org_charter_escalation()}</span>
			<textarea class="field-textarea" rows="2" maxlength={MAX_ESCALATION} bind:value={escalation}></textarea>
		</label>
		<div class="pane-actions">
			<button class="btn primary" disabled={busy || !charterDirty} onclick={() => void saveCharter()}>
				{m.common_action_save()}
			</button>
		</div>
	</section>

	{#if teamPolicy}
		<section class="card">
			<span class="row-label">{m.crew_org_team_policy_title({ name: teamPolicy.name })}</span>
			<p class="row-hint">{m.crew_org_team_policy_hint()}</p>
			{#if teamPolicy.error}
				<p class="row-hint warn">{m.crew_org_team_policy_error()}</p>
			{:else if teamPolicy.rules.length === 0 && !teamHasBudget(teamPolicy)}
				<p class="row-hint">{m.crew_org_team_policy_none()}</p>
			{/if}
			<ul class="rules">
				{#each teamPolicy.rules as r (r.id)}
					<li>
						<span class="effect {r.effect}">{effectText(r.effect)}</span>
						<span>{r.label ?? r.id}</span>
						{#if r.reason}<span class="row-hint">{r.reason}</span>{/if}
					</li>
				{/each}
			</ul>
			{#if teamHasBudget(teamPolicy)}
				<p class="row-hint">{m.crew_org_team_policy_budget()}</p>
			{/if}
		</section>
	{/if}
{/if}

<style>
	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.buttons {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		gap: 6px;
	}
	.btn {
		font: inherit;
		font-size: 12px;
		padding: 5px 10px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		cursor: default;
	}
	.btn:hover:not(:disabled) {
		border-color: var(--ca-action-focus, var(--ca-brand-main));
	}
	.btn:disabled {
		opacity: 0.5;
	}
	.btn.primary {
		background: var(--ca-brand-main);
		border-color: transparent;
		color: var(--ca-text-on-brand, #fff);
	}
	.rules {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12.5px;
	}
	.rules li {
		display: flex;
		align-items: baseline;
		gap: 8px;
		flex-wrap: wrap;
	}
	.effect {
		font-size: 11px;
		padding: 1px 6px;
		border-radius: 5px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
	.effect.deny {
		color: var(--ca-semantic-danger, var(--ca-semantic-warning));
	}
	.warn {
		color: var(--ca-semantic-warning);
	}
</style>
