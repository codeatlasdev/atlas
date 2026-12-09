<script lang="ts">
	/**
	 * The teams of one crew group and what the group is for (#698): add, rename, delete a team, give it a mission, set
	 * its policy. A team's policy is the same rules and budget as the crew's (docs/crew.md, "Policy"), applied to every
	 * member on top of their own; hostd checks it whole when it is saved. Which crewmate is in which team is set on the
	 * crewmate (its Organization settings), never here.
	 */
	import { Button, Dialog, TextField, toast } from "@codeatlasdev/ui";
	import { Trash2 } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import type { CrewGroup } from "#lib/crew/groups.ts";
	import { MAX_MISSION, MAX_TEAM_NAME, type CrewTeam } from "#lib/crew/org.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		open = $bindable(false),
		hostKey,
		group,
	}: { open?: boolean; hostKey: string; group: CrewGroup } = $props();

	let mission = $state("");
	let newName = $state("");
	let newMission = $state("");
	let busy = $state(false);

	/** What is typed for each team: its name, mission and policy, from what hostd has when the dialog opens. */
	type Draft = { name: string; mission: string; rules: string; budget: string; error: string };
	let drafts = $state<Record<string, Draft>>({});

	const EXAMPLE =
		'[{"id": "no-deploy", "match": {"argv_prefix": ["bun", "run", "deploy"]}, "effect": "deny"}]';

	async function loadDraft(t: CrewTeam) {
		try {
			const p = await crew.teamPolicy(hostKey, t.id);
			drafts[t.id] = {
				name: t.name,
				mission: t.mission ?? "",
				rules: p.rules.length ? JSON.stringify(p.rules, null, 2) : "",
				budget: Object.keys(p.budget).length ? JSON.stringify(p.budget, null, 2) : "",
				error: "",
			};
		} catch (e) {
			drafts[t.id] = { name: t.name, mission: t.mission ?? "", rules: "", budget: "", error: errText(e) };
		}
	}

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

	const saveMission = () => run(() => crew.setGroupMission(hostKey, group.id, mission.trim()));

	const addTeam = () =>
		run(async () => {
			await crew.createTeam(hostKey, group.id, newName.trim(), newMission.trim() || undefined);
			newName = "";
			newMission = "";
		});

	const saveTeam = (t: CrewTeam) =>
		run(async () => {
			const d = drafts[t.id];
			d.error = "";
			let rules: unknown;
			let budget: unknown;
			try {
				rules = d.rules.trim() ? JSON.parse(d.rules) : [];
				budget = d.budget.trim() ? JSON.parse(d.budget) : {};
			} catch {
				d.error = m.crew_org_teams_json_invalid();
				return;
			}
			if (!Array.isArray(rules) || budget === null || typeof budget !== "object" || Array.isArray(budget)) {
				d.error = m.crew_org_teams_json_shape();
				return;
			}
			const name = d.name.trim();
			const change = {
				...(name !== t.name ? { name } : {}),
				...(d.mission.trim() !== (t.mission ?? "") ? { mission: d.mission.trim() || null } : {}),
			};
			if (Object.keys(change).length) await crew.updateTeam(hostKey, t.id, change);
			await crew.setTeamPolicy(hostKey, t.id, rules, budget as Record<string, unknown>);
			toast.success(m.crew_org_teams_saved({ name }));
		});

	const removeTeam = (t: CrewTeam) =>
		run(async () => {
			const ok = await confirmDialog(m.crew_org_teams_delete_confirm({ name: t.name }), {
				confirmLabel: m.common_action_delete(),
				destructive: true,
			});
			if (ok) await crew.deleteTeam(hostKey, t.id);
		});
</script>

<Dialog bind:open title={m.crew_org_teams_title({ name: group.name })} class="org-teams">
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
				<details class="team">
					<summary>
						<span class="team-name">{t.name}</span>
						<span class="hint">{m.crew_org_teams_members({ count: t.members.length })}</span>
					</summary>
					{#if d}
						<label class="row">
							<span>{m.crew_org_teams_name()}</span>
							<input class="field compact" maxlength={MAX_TEAM_NAME} bind:value={d.name} autocomplete="off" />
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
								bind:value={d.budget}></textarea>
							<span class="hint">{m.crew_org_teams_budget_hint()}</span>
						</label>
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
