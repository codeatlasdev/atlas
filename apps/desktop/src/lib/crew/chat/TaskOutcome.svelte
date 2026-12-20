<!--
	How a task ends, under its reply. A task that ended well: how long it worked and how many steps (opening what it did),
	the tools it used, what it spent, the pull request when the result names one, and what to do next (follow up, copy the
	whole reply; never a silent run again). A task that failed: one human sentence, how much finished before it stopped,
	and Retry / Edit request. Cancelled is not a failure and stays a quiet line (TaskMessage).
-->
<script lang="ts">
	import { CopyButton, Button } from "@codeatlasdev/ui";
	import { GitPullRequest } from "@lucide/svelte";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { taskAccountName } from "#lib/crew/accounts/accounts.ts";
	import { toolsUsed, prLink } from "#lib/crew/run/timeline.ts";
	import WorkedFold from "#lib/crew/run/WorkedFold.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import EngineSetupCard from "./EngineSetupCard.svelte";
	import { setupCardFor } from "./engineSetup.ts";
	import PartialReply from "./PartialReply.svelte";
	import TaskRetryActions from "./TaskRetryActions.svelte";
	import { composerOf, failureSentence, finishedSteps, workedMs } from "./taskOutcome.ts";
	import { fmtTokens } from "./taskView.ts";

	let {
		task: t,
		crewmate,
		hostKey,
		chat,
		now,
	}: { task: CrewmateTask; crewmate: Crewmate; hostKey: string; chat: ChatState; now?: number } = $props();

	const failed = $derived(t.state === "failed");
	/** The engine cannot work on the server: the crewmate says so and the card has the one button that fixes it (on the newest such task only). */
	const setup = $derived(setupCardFor(t, crew.tasks));
	const run = $derived(crew.runs[t.id]);
	const tools = $derived(toolsUsed(run?.rows ?? []));
	const pr = $derived(prLink(t.result, t.review?.pr_url));
	const done = $derived(finishedSteps(run, t.steps));
	/** The engine account the task ran on, said only on a server with several for the engine (hostd leaves `run.account` out otherwise). */
	const ranOn = $derived(taskAccountName(t.run?.account));
	let root = $state<HTMLElement | undefined>();

	/** The next message continues this task: the box names it, and hostd starts the new task from this one's work. What is typed stays. */
	function followUp() {
		chat.startFollowUp(t);
		queueMicrotask(() => {
			const box = composerOf(root ?? null);
			box?.focus();
			box?.setSelectionRange(box.value.length, box.value.length);
		});
	}
</script>

<div class="outcome" class:failed bind:this={root}>
	{#if setup}
		<EngineSetupCard task={t} {crewmate} {hostKey} {chat} />
	{:else if failed}
		<div class="bubble in error ca-selectable">{failureSentence(t)}</div>
		<div class="facts">
			<span>{done > 0 ? m.crew_live_failed_done_before({ count: done }) : m.crew_live_failed_none()}</span>
			{#if ranOn}<span>{m.crew_accounts_task_ran_on({ name: ranOn })}</span>{/if}
		</div>
	{/if}
	{#if failed}<PartialReply taskId={t.id} {chat} />{/if}
	<WorkedFold
		taskId={t.id}
		steps={t.steps ?? []}
		title={t.title}
		durationMs={workedMs(t)}
		{now}
		keepText={failed}
	/>
	{#if !failed}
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
	{/if}
	{#if setup}
		<!-- Retry is on the card, once the engine says it is signed in. -->
	{:else if failed}
		<TaskRetryActions task={t} {crewmate} {hostKey} {chat} />
	{:else}
		<div class="actions">
			<Button size="sm" variant="ghost" onclick={followUp}>{m.crew_live_follow_up()}</Button>
			<CopyButton value={t.reply_full ?? t.result ?? ""} label={m.common_action_copy()} size="sm" />
		</div>
	{/if}
</div>

<style>
	.outcome {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		margin-top: 4px;
		min-width: 0;
	}
	.facts {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 10px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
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
		margin-top: 2px;
	}
</style>
