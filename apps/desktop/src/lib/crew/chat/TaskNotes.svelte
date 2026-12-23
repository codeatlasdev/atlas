<!--
	Under a crew task, what hostd knows beyond its reply: the card of a tool that keeps being refused, why a task did not
	finish and where it stopped (with the setting that fixes it), and whether the message about it reached you.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate, CrewmateTask, TaskNeed } from "#lib/crew.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { toast } from "@codeatlasdev/ui";
	import { causeText, deliveriesText, needSection, needText, stoppedText } from "./taskNotes.ts";

	let { task: t, crewmate, hostKey }: { task: CrewmateTask; crewmate: Crewmate; hostKey: string } = $props();

	const live = $derived(!["done", "failed", "cancelled"].includes(t.state));
	const needs = $derived(live ? (t.needs ?? []) : []);
	const ended = $derived(t.ended_because);
	const cause = $derived(ended ? causeText(ended) : "");
	const stopped = $derived(ended ? stoppedText(ended) : "");
	const delivered = $derived(deliveriesText(t));
	/** A message that did not arrive or still waits is worth sending again. */
	const lost = $derived((t.deliveries ?? []).some((d) => d.state === "failed" || d.state === "held"));

	function call(cmd: string, args: Record<string, unknown>) {
		hostCall(cmd, { ...(hostKey ? { host: hostKey } : {}), id: crewmate.id, task: t.id, ...args }).catch(
			(e) => toast.error(errText(e)),
		);
	}

	/** The rule whose dialog is open, by id. */
	let rule = $state<string>();

	function open(n: TaskNeed) {
		if (n.kind === "rule") rule = n.what;
		else crewNav.openProfile(hostKey, crewmate.id, needSection(n));
	}
</script>

{#each needs as n (n.kind + n.what)}
	<div class="need" data-task-need role="note">
		<p class="text">{needText(n, crewmate.name)}</p>
		<div class="actions">
			<Button size="sm" onclick={() => open(n)}>{m.crew_live_need_open()}</Button>
			<Button size="sm" variant="ghost" onclick={() => call("crew_task_unblock", {})}>
				{m.crew_live_need_retry()}
			</Button>
			<Button size="sm" variant="ghost" onclick={() => call("crew_task_unblock", { skip: true })}>
				{m.crew_live_need_skip()}
			</Button>
		</div>
	</div>
{/each}
{#if ended && (cause || stopped)}
	<div class="ended" data-task-ended>
		{#if cause}<span>{cause}</span>{/if}
		{#if stopped}<span class="stopped">{stopped}</span>{/if}
		{#if ended.class === "wall_time" || ended.class === "budget"}
			<Button size="sm" variant="ghost" onclick={() => crewNav.openProfile(hostKey, crewmate.id, "usage")}>
				{m.crew_live_ended_raise()}
			</Button>
		{:else if ended.class === "policy_refused"}
			<Button size="sm" variant="ghost" onclick={() => (rule = ended.rule)}>
				{m.crew_live_ended_open_rule()}
			</Button>
		{/if}
	</div>
{/if}
{#if rule}
	{#await import("./RuleDialog.svelte") then { default: RuleDialog }}
		<RuleDialog
			bind:open={() => true, () => (rule = undefined)}
			{hostKey}
			crewmateId={crewmate.id}
			ruleId={rule}
		/>
	{/await}
{/if}
{#if t.outcome === "quiet" && !delivered}
	<div class="delivered" data-task-quiet>{m.crew_live_quiet_nobody_told()}</div>
{/if}
{#if delivered}
	<div class="delivered" data-task-delivery>
		<span>{delivered}</span>
		{#if lost}
			<Button size="sm" variant="ghost" onclick={() => call("crewmate_notify_again", {})}>
				{m.crew_live_delivery_again()}
			</Button>
		{/if}
	</div>
{/if}

<style>
	.need {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		margin-top: 6px;
		padding: 10px 12px;
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-vibrancy-fill);
		max-width: 520px;
	}
	.text {
		margin: 0;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	.actions,
	.ended,
	.delivered {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 10px;
	}
	.ended,
	.delivered {
		margin-top: 4px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.stopped {
		font-style: italic;
	}
</style>
