<!--
	What the crew adds under a task's turn: the card it waits on, how it ended and what to review, what a queued one can
	still do, and the task's menu. Its words and steps are the shared thread's.
-->
<script lang="ts">
	import QuestionCard from "#lib/chat/QuestionCard.svelte";
	import SentMessage from "#lib/chat/SentMessage.svelte";
	import { Button, CopyButton, DropdownMenu, DropdownMenuItem, toast } from "@codeatlasdev/ui";
	import { Check, Copy, Ellipsis, Pencil, Square, Terminal, X } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { lookupOf, waitingForLine } from "#lib/crew/delegation.ts";
	import { behindOf } from "#lib/crew/taskState.ts";
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { answererAsAuthor, isShared } from "./authors.ts";
	import AuthorLine from "./AuthorLine.svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import { setupCardFor } from "./engineSetup.ts";
	import ReadOnlyRefused from "./ReadOnlyRefused.svelte";
	import SideNote from "./SideNote.svelte";
	import TaskActionCard from "./TaskActionCard.svelte";
	import TaskNotes from "./TaskNotes.svelte";
	import TaskOutcome from "./TaskOutcome.svelte";
	import TaskRetryActions from "./TaskRetryActions.svelte";
	import TaskReview from "./TaskReview.svelte";
	import { openTaskTerminal, taskHasTerminal } from "./taskOutcome.ts";
	import { settledReview } from "./taskReview.ts";
	import { cardView, expandKey, fmtTime } from "./taskView.ts";

	let {
		task: t,
		crewmate,
		hostKey,
		chat,
		docked,
	}: {
		task: CrewmateTask;
		crewmate: Crewmate;
		hostKey: string;
		chat: ChatState;
		/** The held call this task waits on is docked above the box. */
		docked?: boolean | undefined;
	} = $props();

	const prsCap = $derived(crew.servers.find((s) => s.key === hostKey)?.prsCap === true);
	const people = $derived(sharedPeople(hostKey)?.people ?? null);
	const shared = $derived(isShared(people));
	const lookup = $derived(
		lookupOf(crew.boardEntries, crew.servers.find((s) => s.key === hostKey)?.crewmates ?? []),
	);
	const waitingFor = $derived(waitingForLine(t, lookup));
	const behind = $derived(behindOf(t, crew.tasks));
	const card = $derived(cardView(t, chat.answeredActions));
	/** What a person reviews, once the task settled: never while it runs or waits. */
	const review = $derived(settledReview(t));
	// The local note that a card was answered only bridges an older hostd that keeps the task parked.
	$effect(() => {
		if (t.state !== "waiting_action") chat.forgetAnswered(t.id);
	});
	/** hostd's watchdog heard nothing from the engine: never a wait with no way out. */
	const stalled = $derived(t.state === "running" && crew.runs.get(t.id)?.stalledSince !== undefined);
	const fullKey = $derived(expandKey.full(t.id));
	const setup = $derived(t.state === "failed" && !!setupCardFor(t, crew.tasks));
	const settled = $derived(t.state === "done" || t.state === "failed" || t.state === "cancelled");
	const when = $derived(t.finished_at ?? t.started_at ?? t.ts);

	let unqueuing = $state(false);
	/** Out of the queue (hostd's cancel removes a task that has not started); false, with the reason said, when it stays. */
	async function unqueue(): Promise<boolean> {
		unqueuing = true;
		try {
			await crew.cancelTask(t.id);
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		} finally {
			unqueuing = false;
		}
	}
	async function removeFromQueue() {
		if (await unqueue()) toast.success(m.crew_chat_task_removed_from_queue());
	}
	async function editQueued() {
		if (await unqueue()) await chat.editTask(t);
	}
	function copyId() {
		void navigator.clipboard
			.writeText(t.id)
			.then(() => marked("copied").success(m.crew_live_id_copied()))
			.catch((e) => toast.error(errText(e)));
	}
</script>

<div class="after">
	{#if t.side}<SideNote task={t} name={crewmate.name} {chat} />{/if}
	{#if t.state === "queued" && t.side?.state !== "answering"}
		<div class="row end words">
			<button
				type="button"
				class="tb-btn"
				disabled={unqueuing}
				aria-label={m.crew_chat_task_remove_from_queue()}
				title={m.crew_chat_task_remove_from_queue()}
				onclick={() => void removeFromQueue()}
			>
				<X size={13} aria-hidden="true" />
			</button>
			<Button size="sm" variant="ghost" disabled={unqueuing} onclick={() => void editQueued()}>
				{m.common_action_edit()}
			</Button>
			{#if behind}
				<Button size="sm" variant="ghost" onclick={() => (crew.focusTask = behind.id)}>
					{m.crew_chat_task_message_show_previous()}
				</Button>
			{/if}
		</div>
	{/if}

	<!-- A choice given mid-task stays in the conversation: the question, then the pick as the person's own message. -->
	{#if card.pick}
		{#if (shared || t.answer_by?.kind === "end_user") && t.answer_by}
			<AuthorLine author={answererAsAuthor(t.answer_by)} {people} device={t.answer_by.device} align="start" />
		{/if}
		{#if t.action?.kind === "choose" || t.action?.kind === "input"}
			<QuestionCard
				ask={{
					question: t.action.kind === "choose" ? t.action.question : t.action.label,
					options: [],
					answer: { text: card.pick },
				}}
			/>
		{:else}
			<SentMessage sent={{ text: card.pick }} open ontoggle={() => {}} />
		{/if}
	{/if}

	{#if stalled}
		<div class="row">
			{#if taskHasTerminal(crewmate, t)}
				<Button size="sm" variant="ghost" onclick={() => void openTaskTerminal(hostKey, crewmate, t)}>
					{m.crew_chat_task_message_open_terminal()}
				</Button>
			{/if}
			<Button size="sm" variant="ghost" disabled={chat.isStopping(t.id)} onclick={() => void chat.stop(t.id)}>
				{chat.isStopping(t.id) ? m.crew_chat_header_stopping() : m.crew_chat_header_stop()}
			</Button>
		</div>
	{/if}
	{#if t.state === "running" && waitingFor}<div class="meta">{waitingFor}</div>{/if}

	{#if card.live && t.action && t.state === "waiting_action"}
		<TaskActionCard
			action={t.action}
			taskId={t.id}
			crewmateId={crewmate.id}
			crewmateName={crewmate.name}
			{hostKey}
			attachments={t.attachments}
			forEndUser={t.for_end_user}
			{chat}
			{docked}
		/>
	{/if}

	{#if t.state === "done"}
		{#if t.action?.kind === "add_trigger" && t.answer}
			<div class="task-note">
				{#if t.answer === "add"}
					<Check size={12} aria-hidden="true" /> {m.crew_chat_task_reply_automation_added()}
				{:else}
					{m.crew_chat_task_reply_not_added()}
				{/if}
			</div>
		{/if}
		{#if t.summarized}
			<button class="more" onclick={() => chat.setExpanded(fullKey, !chat.expandedResults.has(fullKey))}>
				{chat.expandedResults.has(fullKey)
					? m.crew_chat_task_reply_show_summary()
					: m.crew_chat_task_reply_see_full_reply()}
			</button>
		{/if}
	{/if}
	{#if review}
		<TaskReview
			{review}
			taskId={t.id}
			crewmateId={crewmate.id}
			{hostKey}
			watcher={t.state === "done" && prsCap ? crewmate : undefined}
		/>
	{/if}
	{#if t.state === "done" || t.state === "failed"}
		<TaskOutcome task={t} {crewmate} {hostKey} {chat} />
		{#if t.read_only && t.read_only_refused && !setup}<ReadOnlyRefused task={t} {chat} />{/if}
	{:else if t.state === "cancelled"}
		<TaskRetryActions task={t} {crewmate} {hostKey} {chat} />
	{:else if t.state === "unknown"}
		<div class="task-note">{m.crew_unknown_update()}</div>
	{/if}

	{#if t.needs || t.ended_because || t.deliveries || t.outcome === "quiet"}
		<TaskNotes task={t} {crewmate} {hostKey} />
	{/if}

	{#if t.state !== "queued"}
		<div class="row foot">
			{#if when && settled}<time datetime={new Date(when).toISOString()}>{fmtTime(when)}</time>{/if}
			<div class="tools">
				<!-- A finished task's reply is copied from its outcome (the whole reply); here, the request of any other. -->
				{#if t.state !== "done"}<CopyButton value={t.prompt} label="" size="sm" />{/if}
				<DropdownMenu align="end">
					{#snippet triggerChild(props)}
						<button type="button" {...props} class="tb-btn" aria-label={m.crew_live_menu_label()}>
							<Ellipsis size={14} />
						</button>
					{/snippet}
					<DropdownMenuItem onclick={copyId}>
						{#snippet icon()}<Copy />{/snippet}
						{m.crew_live_menu_copy_id()}
					</DropdownMenuItem>
					{#if !settled}
						{#await import("#lib/crew/FollowItem.svelte") then { default: FollowItem }}
							<FollowItem {hostKey} followKey={`task:${t.id}`} />
						{/await}
					{/if}
					{#if settled}
						<DropdownMenuItem onclick={() => void chat.editTask(t)}>
							{#snippet icon()}<Pencil />{/snippet}
							{m.crew_chat_task_edit_and_resend()}
						</DropdownMenuItem>
					{/if}
					{#if taskHasTerminal(crewmate, t)}
						<DropdownMenuItem onclick={() => void openTaskTerminal(hostKey, crewmate, t)}>
							{#snippet icon()}<Terminal />{/snippet}
							{m.crew_chat_task_message_open_terminal()}
						</DropdownMenuItem>
					{/if}
					{#if t.state === "running"}
						<DropdownMenuItem
							variant="destructive"
							disabled={chat.isStopping(t.id)}
							onclick={() => void chat.stop(t.id)}
						>
							{#snippet icon()}<Square />{/snippet}
							{chat.isStopping(t.id) ? m.crew_chat_header_stopping() : m.crew_chat_header_stop()}
						</DropdownMenuItem>
					{/if}
				</DropdownMenu>
			</div>
		</div>
	{/if}
</div>

<style>
	.after {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
	}
	.end {
		justify-content: flex-end;
	}
	/* Actions that are only words line their words up with the column, not the box their press fills. */
	.words {
		--ca-btn-sm-padding-x: 8px;
		--ca-btn-sm-height: 26px;
		margin-inline: -8px;
	}
	.meta,
	.foot {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	/* The menu is there for the pointer and the keyboard, quiet otherwise. */
	.tools {
		display: flex;
		align-items: center;
		margin-left: auto;
		opacity: 0;
	}
	.after:hover .tools,
	.after:focus-within .tools {
		opacity: 1;
	}
	.more {
		align-self: flex-start;
		padding: 2px 0;
		border: none;
		background: none;
		font-size: 11.5px;
		color: var(--ca-brand-main);
		cursor: default;
	}
	.tb-btn {
		all: unset;
		box-sizing: border-box;
		width: 26px;
		height: 26px;
		border-radius: 5px;
		color: var(--ca-text-secondary);
		cursor: default;
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.tb-btn:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.tb-btn:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
