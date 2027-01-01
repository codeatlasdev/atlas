<script lang="ts">
	/**
	 * TaskActionCard — the card shown while a task is `waiting_action`: connect GitHub, provide a secret, answer a
	 * question, pick an option, sign in to the engine, approve an automation, or decide on work Atlas's guards refused. One card, one header and one
	 * Cancel path for every kind; the free-text kinds share ActionTextAnswer.
	 */
	import { Button, Spinner } from "@codeatlasdev/ui";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import type { TaskAction } from "#lib/crew.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { describeTrigger } from "#lib/crew/automations.ts";
	import { budgetDetail, budgetTitle } from "#lib/crew/budget.ts";
	import GithubDeviceFlow from "#lib/crew/GithubDeviceFlow.svelte";
	import Card from "#lib/chat/Card.svelte";
	import QuestionCard from "#lib/chat/QuestionCard.svelte";
	import ActionTextAnswer from "./ActionTextAnswer.svelte";
	import ChoiceOther from "./ChoiceOther.svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import type { Attachment } from "#lib/crew/attachments.ts";
	import ActionImages from "./ActionImages.svelte";
	import VoiceMic from "./VoiceMic.svelte";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import TaskImages from "./TaskImages.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { authorName, type Author } from "#lib/crew/chat/authors.ts";

	interface Props {
		/** The task's images (`Task.attachments`); the card shows the agent's. */
		attachments?: Attachment[];
		action: TaskAction;
		taskId: string;
		crewmateId: string;
		crewmateName: string;
		hostKey: string;
		chat: ChatState;
		/** The end user this card is a question to (#1394): the card is read-only for the team, only they answer it. */
		forEndUser?: Author;
		/** The held call of this card is docked above the box, which says it all: only the way out stays here. */
		docked?: boolean | undefined;
	}

	let {
		action,
		taskId,
		crewmateId,
		crewmateName,
		hostKey,
		attachments = [],
		chat,
		forEndUser,
		docked = false,
	}: Props = $props();

	/** What the card is about: the agent's own captures (a user's image is under their prompt, not here). */
	const agentImages = $derived(attachments.filter((a) => a.source === "agent"));
	/** The sentences under the title, for the two kinds that can be retried. */
	const reasons = $derived(
		action.kind === "refused" ? action.reasons : action.kind === "prove_ui" ? [action.reason] : [],
	);

	const flow = $derived(githubCrew.flows.get(hostKey));
	const polling = $derived(githubCrew.isPolling(hostKey));
	const status = $derived(githubCrew.statuses.get(hostKey));
	const submitting = $derived(chat.actionSubmitting.has(taskId));

	/** An after-crewmate automation holds the crewmate's id: the name people know. */
	const crewmateNameOf = (id: string) =>
		crew.servers.find((s) => s.key === hostKey)?.crewmates.find((c) => c.id === id)?.name;

	const answer = (value: string) => void chat.answerAction(taskId, crewmateId, value);
	const cancel = () => void chat.cancelAction(taskId, crewmateId);

	/**
	 * The microphone of a choice card: the transcript goes to hostd, which matches it to one option (or says it could
	 * not). The card never picks an option from words itself; it closes only when hostd answered the action.
	 */
	// svelte-ignore state_referenced_locally (the chat of a card never changes; the ids are read at each use)
	const voice = chat.voiceAnswer(
		"choice",
		(transcript) => chat.actionVoice(taskId, crewmateId, transcript),
		(_, view) => {
			if (view.decided && "choice" in view.decided) chat.settleAction(taskId, view.decided.choice);
		},
	);

	/** The kinds where a yes runs something or lets it through: their frame alarms, as an approval's does. */
	const risky = $derived(
		["approval", "delegation", "refused", "prove_ui", "uncertain_call"].includes(action.kind),
	);
	const title = $derived.by(() => {
		switch (action.kind) {
			case "connect_github":
				return m.crew_chat_task_action_card_connect_github_to_continue();
			case "provide_secret":
			case "input":
				return action.label;
			case "choose":
				return action.question;
			case "sign_in_engine":
				return m.crew_chat_task_action_card_sign_in_to_engine({ engine: action.engine });
			case "add_trigger":
				return m.crew_chat_task_action_card_wants_to_add_automation({ crewmateName });
			case "unknown":
				return m.crew_unknown_update();
			case "approval":
				return m.crew_chat_task_action_card_approval_title({ tool: action.tool });
			case "unattended_engine":
				return m.crew_chat_task_action_card_unattended_title({ engine: action.engine });
			case "budget":
				return budgetTitle(action.limit, crewmateName);
			case "engine_limit":
				return m.crew_accounts_card_title({ crewmateName });
			case "delegation":
				return m.crew_chat_task_action_card_delegation_title({ from: action.from_name, crewmateName });
			case "dropped":
				return m.crew_chat_task_action_card_dropped_title({ crewmateName });
			case "prove_ui":
				return m.crew_chat_task_action_card_prove_ui_failed({ crewmateName });
			case "refused":
				return m.crew_chat_task_action_card_work_refused({ crewmateName });
			case "uncertain_call":
				return m.crew_chat_task_action_card_uncertain_title({ crewmateName });
			default:
				return (action as { label?: string }).label ?? m.crew_chat_task_action_card_response_needed();
		}
	});

	function setInput(value: string) {
		chat.actionInputs = { ...chat.actionInputs, [taskId]: value };
	}
	function setSecret(value: string) {
		chat.actionSecrets = { ...chat.actionSecrets, [taskId]: value };
	}
</script>

{#if docked && action.kind === "approval"}
	<div>
		<Button variant="ghost" size="sm" onclick={cancel}>{m.crew_chat_task_action_card_cancel_task()}</Button>
	</div>
{:else}
	<div role="alert">
		{#if action.kind === "choose" && !forEndUser}
			<QuestionCard
				ask={{ question: action.question, options: action.options.map((o) => ({ key: o, title: o })) }}
				letters
				onpick={submitting ? undefined : answer}
				{more}
				actions={mic}
			/>
		{:else}
			<Card {title} calm={!risky}>
				{@render body()}
			</Card>
		{/if}
	</div>
{/if}

{#snippet more(letter: string)}
	<ChoiceOther
		bind:draft={chat.cardDrafts[`choose:${taskId}`]}
		{letter}
		disabled={submitting}
		onsubmit={answer}
	/>
{/snippet}

{#snippet mic()}
	<VoiceMic
		session={voice}
		disabled={submitting}
		unsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)}
	/>
{/snippet}

{#snippet body()}
	{#if forEndUser && (action.kind === "choose" || action.kind === "input")}
		<!-- A question to an end user of an app (#1394): the team reads it and whom it waits for, and can end the task. -->
		{#if action.kind === "input" && action.reason}
			<div class="action-reason">{action.reason}</div>
		{:else if action.kind === "choose"}
			<ul class="action-reasons">
				{#each action.options as opt (opt)}
					<li>{opt}</li>
				{/each}
			</ul>
		{/if}
		<div class="action-reason" role="status">
			{m.crew_chat_people_waiting_for({ who: authorName(forEndUser) })}
		</div>
		<div class="action-btns">
			<Button variant="ghost" size="sm" disabled={submitting} onclick={cancel}>
				{m.crew_chat_task_action_card_cancel_task()}
			</Button>
		</div>
	{:else if action.kind === "connect_github"}
		<div class="action-reason">{action.reason}</div>
		{#if status?.login}
			<div class="action-connected">
				{m.crew_chat_task_action_card_connected_as_login({ account: `@${status.login}` })}
			</div>
		{:else if flow}
			<GithubDeviceFlow {flow} {polling} oncancel={() => githubCrew.stopPolling(hostKey)} />
		{:else}
			<div class="action-btns">
				<Button
					size="sm"
					disabled={githubCrew.isStarting(hostKey)}
					onclick={() => void githubCrew.startLogin(hostKey)}
				>
					{#if githubCrew.isStarting(hostKey)}
						<Spinner size={12} />{m.crew_workspace_github_accounts_connecting()}
					{:else}
						{m.crew_chat_task_action_card_connect()}
					{/if}
				</Button>
				<Button variant="ghost" size="sm" onclick={cancel}>
					{m.crew_chat_task_action_card_cancel_task()}
				</Button>
			</div>
			{#if githubCrew.errors.get(hostKey)}
				<div class="action-reason" role="status">{githubCrew.errors.get(hostKey)}</div>
			{/if}
		{/if}
	{:else if action.kind === "provide_secret"}
		<div class="action-reason">{action.reason}</div>
		<ActionTextAnswer
			type="password"
			placeholder={m.crew_chat_task_action_card_enter_value()}
			label={action.label}
			value={chat.actionSecrets[taskId] ?? ""}
			{submitting}
			onchange={setSecret}
			onsubmit={answer}
			oncancel={cancel}
		/>
	{:else if action.kind === "input"}
		{#if action.reason}
			<div class="action-reason">{action.reason}</div>
		{/if}
		<ActionTextAnswer
			placeholder={action.placeholder ?? ""}
			label={action.label}
			submitOnEnter
			value={chat.actionInputs[taskId] ?? ""}
			{submitting}
			onchange={setInput}
			onsubmit={answer}
			oncancel={cancel}
		/>
	{:else if action.kind === "sign_in_engine"}
		<div class="action-reason">{m.crew_chat_task_action_card_sign_in_hint({ engine: action.engine })}</div>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("done")}>{m.common_action_done()}</Button>
			<Button variant="ghost" size="sm" onclick={cancel}>{m.common_action_cancel()}</Button>
		</div>
	{:else if action.kind === "add_trigger"}
		<div class="action-reason">{action.reason}</div>
		<div class="action-detail">{describeTrigger(action.trigger, undefined, crewmateNameOf)}</div>
		{#if action.prompt}
			<div class="action-reason">{action.prompt}</div>
		{/if}
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("add")}>{m.common_action_add()}</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("skip")}>
				{m.crew_chat_task_action_card_not_now()}
			</Button>
		</div>
	{:else if action.kind === "unknown"}
		<div class="action-btns">
			<Button variant="ghost" size="sm" onclick={cancel}>{m.common_action_cancel()}</Button>
		</div>
	{:else if action.kind === "approval"}
		<div class="action-reason">
			{m.crew_chat_task_action_card_approval_body({ time: dateTime(action.expires_at * 1000) })}
		</div>
		<div class="action-btns">
			<Button variant="ghost" size="sm" onclick={cancel}>{m.crew_chat_task_action_card_cancel_task()}</Button>
		</div>
	{:else if action.kind === "unattended_engine"}
		<div class="action-reason">
			{m.crew_chat_task_action_card_unattended_hint({ engine: action.engine })}
		</div>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("retry")}>
				{m.common_action_retry()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={cancel}>
				{m.crew_chat_task_action_card_cancel_task()}
			</Button>
		</div>
	{:else if action.kind === "budget"}
		<div class="action-reason">{budgetDetail(action.limit, action.used, action.max)}</div>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("raise")}>
				{m.crew_budget_card_raise()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("stop")}>
				{m.crew_budget_card_stop()}
			</Button>
		</div>
	{:else if action.kind === "engine_limit"}
		<div class="action-reason">
			{m.crew_accounts_card_detail({
				engine: builtinAgent(action.engine)?.label ?? action.engine,
				time: dateTime(action.until * 1000, { hour: "2-digit", minute: "2-digit" }),
			})}
		</div>
		<ul class="action-reasons">
			{#each action.accounts as a (a.id)}
				<li>
					{m.crew_accounts_card_account_back({
						name: a.label || m.crew_accounts_default(),
						time: dateTime(a.until * 1000, { hour: "2-digit", minute: "2-digit" }),
					})}
				</li>
			{/each}
		</ul>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("retry")}>
				{m.crew_accounts_card_retry()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("stop")}>
				{m.crew_accounts_card_stop()}
			</Button>
		</div>
	{:else if action.kind === "delegation"}
		<div class="action-reason">{m.crew_chat_task_action_card_delegation_hint()}</div>
		<!-- What the other agent wrote: quoted data, never a line of the card's own. -->
		<blockquote class="action-detail ca-selectable">{action.objective}</blockquote>
		<!-- The rest of what the recipient will read: the owner approves all of it, not only the objective. -->
		{#if action.context || action.paths?.length}
			<details class="action-detail delegation-more">
				<summary>
					{m.crew_chat_task_action_card_delegation_details({
						chars: action.context_chars ?? 0,
						paths: action.paths?.length ?? 0,
					})}
				</summary>
				{#if action.context}
					<blockquote class="ca-selectable delegation-context">{action.context}</blockquote>
					{@const more = (action.context_chars ?? 0) - action.context.length}
					{#if more > 0}
						<div class="action-reason">
							{m.crew_chat_task_action_card_delegation_cut({ more })}
						</div>
					{/if}
				{/if}
				{#if action.paths?.length}
					<ul class="delegation-paths">
						{#each action.paths as path}
							<li class="ca-selectable"><code>{path}</code></li>
						{/each}
					</ul>
				{/if}
			</details>
		{/if}
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("allow")}>
				{m.crew_chat_approval_prompt_allow()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("deny")}>
				{m.crew_chat_approval_prompt_deny()}
			</Button>
		</div>
	{:else if action.kind === "dropped"}
		<div class="action-reason">
			{m.crew_chat_task_action_card_dropped_detail({ dropped: action.dropped, cap: action.cap })}
		</div>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("dismiss")}>
				{m.crew_chat_task_action_card_dismiss()}
			</Button>
		</div>
	{:else if action.kind === "refused" || action.kind === "prove_ui"}
		{#if agentImages.length}
			<TaskImages attachments={agentImages} {taskId} {crewmateId} {hostKey} align="start" />
		{/if}
		<ul class="action-reasons">
			{#each reasons as reason (reason)}
				<li>{reason}</li>
			{/each}
		</ul>
		<!-- The marked screenshot goes with a retry, never with an override (hostd refuses it there). -->
		<ActionImages
			images={chat.actionImages[taskId] ?? []}
			disabled={submitting}
			onfiles={(files) => void chat.attachToAction(taskId, files)}
			onremove={(i) => chat.removeActionImage(taskId, i)}
		/>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("retry")}>
				{m.crew_chat_task_action_card_retry_with_these_reasons()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("override")}>
				{m.crew_chat_task_action_card_override()}
			</Button>
		</div>
	{:else if action.kind === "uncertain_call"}
		<div class="action-reason">{m.crew_chat_task_action_card_uncertain_body()}</div>
		<ul class="action-reasons">
			{#each action.calls as call (call.call_id)}
				<li><code>{call.summary || call.tool}</code></li>
			{/each}
		</ul>
		<div class="action-btns">
			<Button size="sm" disabled={submitting} onclick={() => answer("happened")}>
				{m.crew_chat_task_action_card_uncertain_happened()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={() => answer("not_happened")}>
				{m.crew_chat_task_action_card_uncertain_not_happened()}
			</Button>
			<Button variant="ghost" size="sm" disabled={submitting} onclick={cancel}>
				{m.crew_chat_task_action_card_cancel_task()}
			</Button>
		</div>
	{:else}
		<ActionTextAnswer
			label={m.crew_chat_task_action_card_response()}
			value={chat.actionInputs[taskId] ?? ""}
			{submitting}
			onchange={setInput}
			onsubmit={answer}
			oncancel={cancel}
		/>
	{/if}
{/snippet}

<style>
	.action-reason {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.action-connected {
		font-size: 12px;
		color: var(--ca-semantic-success);
	}
	.action-btns {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	.action-btns :global(button) {
		white-space: nowrap;
	}
	.action-reasons {
		margin: 0;
		padding-left: 18px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.delegation-more {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.delegation-context {
		margin: 6px 0;
		white-space: pre-wrap;
	}
	.delegation-paths {
		margin: 4px 0 0;
		padding-left: 18px;
	}
</style>
