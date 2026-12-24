<script lang="ts">
	import { discardGuard } from "#lib/discardGuard.ts";
	/**
	 * The teams of one crew group and what the group is for (#698): add, rename, delete a team, give it a mission, set
	 * its policy. A team's policy is the same rules and budget as the crew's (docs/crew.md, "Policy"), applied to every
	 * member on top of their own; hostd checks it whole when it is saved. Which crewmate is in which team is set on the
	 * crewmate (its Organization settings), never here.
	 */
	import { Button, Dialog, TextField, toast } from "@codeatlasdev/ui";
	import { tick } from "svelte";
	import { Trash2 } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import type { CrewGroup } from "#lib/crew/groups.ts";
	import { MAX_MISSION, MAX_TEAM_NAME, type CrewTeam } from "#lib/crew/org.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import * as org from "#lib/crew/org/orgActions.ts";
	import { planTeamSave, type TeamDraft } from "#lib/crew/org/teamSave.ts";

	let {
		open = $bindable(false),
		hostKey,
		group,
		teamId,
	}: {
		open?: boolean;
		hostKey: string;
		group: CrewGroup;
		/** The team whose section opens, with the cursor in its name (the pencil of a team column). */
		teamId?: string;
	} = $props();

	let mission = $state("");
	let newName = $state("");
	let newMission = $state("");
	let busy = $state(false);

	/** What is typed for each team: its name, mission and policy, from what hostd has when the dialog opens. */
	type Draft = TeamDraft & { error: string };
	let drafts = $state<Record<string, Draft>>({});

	const EXAMPLE =
		'[{"id": "no-deploy", "match": {"argv_prefix": ["bun", "run", "deploy"]}, "effect": "deny"}]';

	async function loadDraft(t: CrewTeam) {
		try {
			const p = await org.teamPolicy(hostKey, t.id);
			const rules = p.rules.length ? JSON.stringify(p.rules, null, 2) : "";
			const budget = Object.keys(p.budget).length ? JSON.stringify(p.budget, null, 2) : "";
			drafts[t.id] = {
				name: t.name,
				mission: t.mission ?? "",
				rules,
				budget,
				loaded: { rules, budget },
				error: "",
			};
		} catch (e) {
			// The boxes stay empty and locked: saving the team's name must never write an empty policy over the real one.
			drafts[t.id] = {
				name: t.name,
				mission: t.mission ?? "",
				rules: "",
				budget: "",
				loaded: null,
				error: errText(e),
			};
		}
	}

	const dismiss = discardGuard(
		() =>
			mission !== (group.mission ?? "") ||
			!!(newName.trim() || newMission.trim()) ||
			group.teams.some((t) => {
				const d = drafts[t.id];
				return (
					!!d &&
					(d.name !== t.name ||
						d.mission !== (t.mission ?? "") ||
						(!!d.loaded && (d.rules !== d.loaded.rules || d.budget !== d.loaded.budget)))
				);
			}),
		(v) => (open = v),
	);

	// Every open starts from what hostd has now; a team added later is loaded when it shows up.
	let wasOpen = false;
	$effect(() => {
		if (open && !wasOpen) {
			mission = group.mission ?? "";
			drafts = {};
		}
		wasOpen = open;
		if (open) for (const t of group.teams) if (!(t.id in drafts)) void loadDraft(t);
	});

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const saveMission = () => run(() => org.setGroupMission(hostKey, group.id, mission.trim()));

	const addTeam = () =>
		run(async () => {
			await org.createTeam(hostKey, group.id, newName.trim(), newMission.trim() || undefined);
			newName = "";
			newMission = "";
		});

	const saveTeam = (t: CrewTeam) =>
		run(async () => {
			const d = drafts[t.id];
			d.error = "";
			const plan = planTeamSave(t, d);
			if ("error" in plan) {
				d.error =
					plan.error === "json_invalid" ? m.crew_org_teams_json_invalid() : m.crew_org_teams_json_shape();
				return;
			}
			if (Object.keys(plan.change).length) await org.updateTeam(hostKey, t.id, plan.change);
			if (plan.policy) await org.setTeamPolicy(hostKey, t.id, plan.policy.rules, plan.policy.budget);
			if (plan.policy) d.loaded = { rules: d.rules, budget: d.budget };
			toast.success(m.crew_org_teams_saved({ name: d.name.trim() }));
		});

	/** The team the dialog was opened for: its section is open and the cursor is in its name once it is loaded. */
	let focused = "";
	$effect(() => {
		if (!open || !teamId) {
			focused = "";
			return;
		}
		if (focused === teamId || !(teamId in drafts)) return;
		focused = teamId;
		void tick().then(() => document.getElementById(`team-name-${teamId}`)?.focus());
	});

	const removeTeam = (t: CrewTeam) =>
		run(async () => {
			const ok = await confirmDialog(m.crew_org_teams_delete_confirm({ name: t.name }), {
				confirmLabel: m.common_action_delete(),
				destructive: true,
			});
			if (ok) await org.deleteTeam(hostKey, t.id);
		});
</script>

<Dialog
	bind:open={() => open, dismiss.set}
	title={m.crew_org_teams_title({ name: group.name })}
	class="org-teams"
>
	<div class="body">
		<section>
			<h4>{m.crew_org_teams_mission()}</h4>
			<p class="hint">{m.crew_org_teams_mission_hint()}</p>
			<textarea
				class="field"
				rows="3"
				maxlength={MAX_MISSION}
				aria-label={m.crew_org_teams_mission()}
				bind:value={mission}></textarea>
			<div class="actions">
				<span class="hint">{mission.length}/{MAX_MISSION}</span>
				<Button size="sm" onclick={saveMission} disabled={busy || mission.trim() === (group.mission ?? "")}>
					{m.common_action_save()}
				</Button>
			</div>
		</section>

		<section>
			<h4>{m.crew_org_teams()}</h4>
			<p class="hint">{m.crew_org_teams_hint()}</p>
			{#each group.teams as t (t.id)}
				{@const d = drafts[t.id]}
				<details class="team" open={t.id === teamId || undefined}>
					<summary>
						<span class="team-name">{t.name}</span>
						<span class="hint">{m.crew_org_teams_members({ count: t.members.length })}</span>
					</summary>
					{#if d}
						<label class="row">
							<span>{m.crew_org_teams_name()}</span>
							<input
								id="team-name-{t.id}"
								class="field compact"
								maxlength={MAX_TEAM_NAME}
								bind:value={d.name}
								autocomplete="off"
							/>
						</label>
						<label class="col">
							<span>{m.crew_org_teams_team_mission()}</span>
							<textarea class="field" rows="2" maxlength={MAX_MISSION} bind:value={d.mission}></textarea>
						</label>
						<label class="col">
							<span>{m.crew_org_teams_rules()}</span>
							<textarea
								class="field code"
								rows="6"
								spellcheck="false"
								placeholder={EXAMPLE}
								disabled={d.loaded === null}
								bind:value={d.rules}></textarea>
							<span class="hint">{m.crew_org_teams_rules_hint()}</span>
						</label>
						<label class="col">
							<span>{m.crew_org_teams_budget()}</span>
							<textarea
								class="field code"
								rows="3"
								spellcheck="false"
								placeholder={'{"tasks_per_day": 10}'}
								disabled={d.loaded === null}
								bind:value={d.budget}></textarea>
							<span class="hint">{m.crew_org_teams_budget_hint()}</span>
						</label>
						{#if d.loaded === null}
							<p class="hint">{m.crew_org_teams_policy_locked()}</p>
							<Button size="sm" variant="ghost" onclick={() => void loadDraft(t)}>
								{m.common_action_retry()}
							</Button>
						{/if}
						{#if d.error}<p class="error" role="alert">{d.error}</p>{/if}
						<div class="actions">
							<button
								class="icon"
								title={m.common_action_delete()}
								aria-label={m.common_action_delete()}
								disabled={busy || t.members.length > 0}
								onclick={() => void removeTeam(t)}
							>
								<Trash2 size={13} />
							</button>
							<Button size="sm" onclick={() => void saveTeam(t)} disabled={busy || !d.name.trim()}>
								{m.common_action_save()}
							</Button>
						</div>
						{#if t.members.length > 0}<p class="hint">{m.crew_org_teams_delete_blocked()}</p>{/if}
					{/if}
				</details>
			{:else}
				<p class="hint">{m.crew_org_teams_none()}</p>
			{/each}
			<div class="add">
				<TextField
					placeholder={m.crew_org_teams_name()}
					autocomplete="off"
					bind:value={newName}
					aria-label={m.crew_org_teams_name()}
				/>
				<TextField
					placeholder={m.crew_org_teams_team_mission()}
					autocomplete="off"
					bind:value={newMission}
					aria-label={m.crew_org_teams_team_mission()}
				/>
				<Button size="sm" onclick={addTeam} disabled={busy || !newName.trim()}>
					{m.crew_org_teams_add()}
				</Button>
			</div>
		</section>
	</div>
</Dialog>

<style>
	.body {
		display: flex;
		flex-direction: column;
		gap: 22px;
		width: min(600px, 88vw);
		max-height: 72vh;
		overflow-y: auto;
		padding: 2px 4px;
	}
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h4 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-secondary);
	}
	.error {
		margin: 0;
		font-size: 12px;
		color: var(--ca-semantic-danger, var(--ca-semantic-warning));
	}
	.field {
		width: 100%;
		box-sizing: border-box;
		font: inherit;
		font-size: 13px;
		padding: 8px 10px;
		border-radius: 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
	}
	textarea.field {
		resize: vertical;
		line-height: 1.4;
	}
	.field.code {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 12px;
	}
	.field:focus {
		outline: none;
		border-color: var(--ca-action-focus, var(--ca-brand-main));
	}
	.field.compact {
		width: 220px;
		flex: none;
	}
	.team {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 9px;
	}
	.team[open] {
		gap: 10px;
	}
	summary {
		display: flex;
		align-items: baseline;
		gap: 10px;
		font-size: 13px;
	}
	.team-name {
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		font-size: 13px;
	}
	.col {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 13px;
	}
	.actions {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
	}
	.add {
		display: grid;
		grid-template-columns: 1fr 1fr auto;
		gap: 8px;
		align-items: center;
	}
	.icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.icon:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.icon:disabled {
		opacity: 0.4;
	}
</style>
