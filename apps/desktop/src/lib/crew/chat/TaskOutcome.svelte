<!--
	How a task ends, under its turn. A task that ended well: the tools it used, what it spent, the pull request when the
	result names one, and what to do next (follow up, copy the whole reply; never a silent run again). A task that failed
	(its sentence is the turn's error): how much finished before it stopped, and Retry / Edit request. The engine's
	sign-in card stands in for both when the engine cannot work.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { GitPullRequest } from "@lucide/svelte";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { taskAccountName } from "#lib/crew/accounts/accounts.ts";
	import { toolName } from "#lib/chat/tools.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import EngineSetupCard from "./EngineSetupCard.svelte";
	import { setupCardFor } from "./engineSetup.ts";
	import { prLink, toolsUsed } from "./outcomeFacts.ts";
	import TaskRetryActions from "./TaskRetryActions.svelte";
	import { finishedSteps } from "./taskOutcome.ts";
	import { fmtTokens } from "./taskView.ts";

	let {
		task: t,
		crewmate,
		hostKey,
		chat,
	}: { task: CrewmateTask; crewmate: Crewmate; hostKey: string; chat: ChatState } = $props();

	const failed = $derived(t.state === "failed");
	/** The engine cannot work on the server: the crewmate says so and the card has the one button that fixes it (on the newest such task only). */
	const setup = $derived(setupCardFor(t, crew.tasks));
	const run = $derived(crew.runs.get(t.id));
	const tools = $derived(
		toolsUsed((run?.items ?? []).flatMap((i) => (i.kind === "tool" ? [toolName(i.tool)] : []))),
	);
	const pr = $derived(prLink(t.result, t.review?.pr_url));
	const done = $derived(finishedSteps(run, t.steps));
	/** The engine account the task ran on, said only on a server with several for the engine (hostd leaves `run.account` out otherwise). */
	const ranOn = $derived(taskAccountName(t.run?.account));
</script>

<div class="outcome" class:failed>
	{#if setup}
		<EngineSetupCard task={t} {crewmate} {hostKey} {chat} />
	{:else if failed}
		<div class="facts">
			{done > 0 ? m.crew_live_failed_done_before({ count: done }) : m.crew_live_failed_none()}{#if ranOn}
				{" · "}{m.crew_accounts_task_ran_on({ name: ranOn })}{/if}
		</div>
		<TaskRetryActions task={t} {crewmate} {hostKey} {chat} />
	{:else}
		{@const usage = t.usage}
		<div class="facts">
			{#if tools.names.length > 0}
				<span>
					{tools.more > 0
						? m.crew_live_used_tools_more({ tools: tools.names.join(", "), count: tools.more })
						: m.crew_live_used_tools({ tools: tools.names.join(", ") })}
				</span>
			{/if}
			{#if usage?.input_tokens || usage?.output_tokens}
				<span>
					{m.crew_chat_task_reply_usage_tokens({
						input: fmtTokens(usage.input_tokens ?? 0),
						output: fmtTokens(usage.output_tokens ?? 0),
					})}
				</span>
			{/if}
			{#if usage?.cost_usd}
				<span>
					{formatNumber(usage.cost_usd, {
						style: "currency",
						currency: "USD",
						minimumFractionDigits: 2,
						maximumFractionDigits: 4,
					})}
				</span>
			{/if}
			{#if usage?.model}<span class="model">{usage.model}</span>{/if}
			{#if ranOn}<span>{m.crew_accounts_task_ran_on({ name: ranOn })}</span>{/if}
		</div>
		{#if pr}
			<a class="pr" href={pr} target="_blank" rel="noreferrer noopener">
				<GitPullRequest size={13} aria-hidden="true" />
				<span>{m.crew_chat_task_review_pull_request()}</span>
				<code>{pr.replace("https://github.com/", "")}</code>
			</a>
		{/if}
		<!-- A message answered without running left no work to follow up. -->
		{#if t.side?.route !== "now"}
			<div class="actions">
				<Button size="sm" variant="ghost" onclick={() => chat.startFollowUp(t)}
					>{m.crew_live_follow_up()}</Button
				>
			</div>
		{/if}
	{/if}
</div>

<style>
	.outcome {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		min-width: 0;
	}
	.facts {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 10px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.facts:empty {
		display: none;
	}
	.model {
		font-style: italic;
	}
	.pr {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-brand-main);
		text-decoration: none;
		min-width: 0;
	}
	.pr:hover {
		text-decoration: underline;
	}
	.pr code {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.pr:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
		border-radius: 4px;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
		/* The action is only words: they line up with the column, not the box its press fills. */
		--ca-btn-sm-padding-x: 8px;
		--ca-btn-sm-height: 26px;
		margin-inline: -8px;
	}
</style>
