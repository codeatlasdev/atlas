<!--
	"Open the rule" (#1229, #1233): the policy rule that refused a task, where it is stored, to change or remove. The crew's,
	the team's and the crewmate's files are written from here (`crew_policy_set`, owner only); a shipped, project or
	repository rule is changed where it lives, and this says so.
-->
<script lang="ts">
	import { discardGuard } from "#lib/discardGuard.ts";
	import { Button, Dialog, TextArea, toast } from "@codeatlasdev/ui";
	import { onMount } from "svelte";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { findRule, saveRule, type Found } from "./rulePolicy.ts";

	let {
		open = $bindable(true),
		hostKey,
		crewmateId,
		ruleId,
	}: { open?: boolean; hostKey: string; crewmateId: string; ruleId: string } = $props();

	let found = $state<Found | null>();
	let text = $state("");
	let failed = $state("");
	let busy = $state(false);
	const dismiss = discardGuard(
		() => !!found && text !== JSON.stringify(found.rules[found.index], null, 2),
		(v) => (open = v),
	);

	onMount(async () => {
		try {
			found = await findRule(hostKey, crewmateId, ruleId);
			text = found ? JSON.stringify(found.rules[found.index], null, 2) : "";
		} catch (e) {
			failed = errText(e);
		}
	});

	async function save(remove: boolean) {
		if (!found) return;
		busy = true;
		try {
			await saveRule(hostKey, found, remove ? null : JSON.parse(text));
			open = false;
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}
</script>

<Dialog bind:open={() => open, dismiss.set} title={m.crew_budget_rule_title({ rule: ruleId })}>
	{#if failed}
		<p role="alert">{failed}</p>
	{:else if found === null}
		<p data-rule-elsewhere>{m.crew_budget_rule_elsewhere()}</p>
	{:else if found}
		<p>
			{found.scope === "crew"
				? m.crew_budget_rule_of_crew()
				: found.scope === "team"
					? m.crew_budget_rule_of_team()
					: m.crew_budget_rule_of_crewmate()}
		</p>
		<TextArea label={m.crew_budget_rule_label()} rows={10} bind:value={text} />
		<div class="actions">
			<Button size="sm" disabled={busy} onclick={() => void save(false)}>{m.common_action_save()}</Button>
			<Button size="sm" variant="ghost" disabled={busy} onclick={() => void save(true)}>
				{m.crew_budget_rule_remove()}
			</Button>
		</div>
	{/if}
</Dialog>

<style>
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		margin-top: 12px;
	}
</style>
