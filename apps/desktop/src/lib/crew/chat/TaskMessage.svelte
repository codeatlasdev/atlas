<script lang="ts">
	/**
	 * TaskMessage — one task in the thread: the trigger line, your prompt, a mid-task answer pair, then what the
	 * crewmate says for the task's state (running / done / failed / cancelled / waiting for an action), and the
	 * hover toolbar. Queued tasks show only the prompt and a "Queued" line (with why, when hostd says: "Queued · server busy").
	 * While it runs the crewmate's work is one timeline (its tool rows, its messages, the calls held for you) under a line
	 * that says what it really waits on; a question it asks is a card you answer here. When it ends, the work folds under
	 * "Worked for 4m · 23 steps" and the result leads, with what to do next. A queued task is managed where it stands
	 * (remove, or take it back to the message box); a stopped or failed one keeps the last thing the crewmate said.
	 */
	import { Button, CopyButton, DropdownMenu, DropdownMenuItem, toast } from "@codeatlasdev/ui";
	import { Copy, Ellipsis, Pencil, Square, Terminal, X } from "@lucide/svelte";
	import type { Component } from "svelte";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { errText } from "#lib/api.ts";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { queuedLabel } from "#lib/crew/board/boardText.ts";
	import { ACCOUNTS_AT_LIMIT, STOPPED, taskError } from "#lib/crew/budget.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import CrewTyping from "#lib/crew/CrewTyping.svelte";
	import type { CrewmateLook } from "#lib/crew/look.ts";
	import { msgIn, msgOut } from "#lib/crew/motion.ts";
	import { delegatedByLine, lookupOf, waitingForLine } from "#lib/crew/delegation.ts";
	import { pendingApprovals } from "#lib/crew/runEvents.ts";
	import { workingLine } from "#lib/crew/stepPhrase.ts";
	import ApprovalRow from "#lib/crew/run/ApprovalRow.svelte";
	import TaskTools from "#lib/crew/run/TaskTools.svelte";
	import WorkedFold from "#lib/crew/run/WorkedFold.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import ApprovalPrompt from "./ApprovalPrompt.svelte";
	import ReadOnlyChip from "./ReadOnlyChip.svelte";
	import ReadOnlyRefused from "./ReadOnlyRefused.svelte";
	import AskCard from "./AskCard.svelte";
	import AuthorLine from "./AuthorLine.svelte";
	import { answererAsAuthor, isShared } from "./authors.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import Foldable from "./Foldable.svelte";
	import PartialReply from "./PartialReply.svelte";
	import { replyClicks } from "./replyClicks.ts";
	import TaskActionCard from "./TaskActionCard.svelte";
	import TaskImages from "./TaskImages.svelte";
	import TaskOutcome from "./TaskOutcome.svelte";
	import TaskReply from "./TaskReply.svelte";
	import TaskRetryActions from "./TaskRetryActions.svelte";
	import TaskReview from "./TaskReview.svelte";
	import { engineIdOf, engineLabel } from "./engineSetup.ts";
	import { openTaskTerminal, taskHasTerminal, workedMs } from "./taskOutcome.ts";
	import TaskNotes from "./TaskNotes.svelte";
	import { settledReview } from "./taskReview.ts";
	import { cardView, expandKey, fmtElapsed, fmtTime, sourceLabel } from "./taskView.ts";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		task: CrewmateTask;
		crewmate: Crewmate;
		hostKey: string;
		chat: ChatState;
		groupStart: boolean;
		now: number;
		/** Icon for the trigger line, resolved by the thread. */
		triggerIcon?: Component;
	}

	let { task: t, crewmate, hostKey, chat, groupStart, now, triggerIcon: TrigIcon }: Props = $props();
	/** Whether the server can watch a pull request (`crew_prs`). */
	const prsCap = $derived(crew.servers.find((s) => s.key === hostKey)?.prsCap === true);

	/** The people of the server: a chat with more than one of them names who wrote each message (#1316). */
	const people = $derived(sharedPeople(hostKey)?.people ?? null);
	const updating = $derived(updatingServer(hostKey));
	const shared = $derived(isShared(people));
	/** A person outside the crew is always named, on a server with one person too: the owner must know who is asking (#1317). */
	const byEndUser = $derived(t.author?.kind === "end_user");
	/** Delegation (#694): who handed this task over, and what it waits for when it delegated with `wait`. */
	const lookup = $derived(
		lookupOf(crew.boardEntries, crew.servers.find((s) => s.key === hostKey)?.crewmates ?? []),
	);
	const delegatedBy = $derived(delegatedByLine(t, lookup));
	const waitingFor = $derived(waitingForLine(t, lookup));
	const look = $derived(crewmate.look as CrewmateLook | undefined);
	/**
	 * The call held for you that belongs to this task, found by its pane (`crew:<crewmate>:<task>`): whichever task of a
	 * crewmate that runs several at once, and a task whose run ended at the call (suspended: nothing runs, so it is no
	 * crewmate's `running_task`) alike.
	 */
	const held = $derived(
		crewmate.pending_approval?.pane_key === `crew:${crewmate.id}:${t.id}`
			? crewmate.pending_approval
			: undefined,
	);
	/**
	 * The call is decided: the run events say so (`approval_resolved`), or it was answered from this view. The crewmate
	 * record still carries it a round trip later, and nothing may wait for an OK that was given.
	 */
	const decided = $derived(
		!!held &&
			(!!chat.answeredReqs[held.req] ||
				!!crew.runs[t.id]?.approvals.some((a) => a.req === held.req && a.decision !== undefined)),
	);
	/** The prompt stays for a call answered here (it says what was answered, and by whom); the run's row says the rest. */
	const approval = $derived(held && (!decided || chat.answeredReqs[held.req]) ? held : undefined);
	/** What the owner sent with the prompt (under it) and what the agent captured (under its reply, or on its card). */
	const ownerImages = $derived((t.attachments ?? []).filter((a) => a.source !== "agent"));
	const agentImages = $derived((t.attachments ?? []).filter((a) => a.source === "agent"));
	/** Whether the card is live and what the owner picked (`cardView`: the task's state, and what this view sent). */
	const card = $derived(cardView(t, chat.answeredActions));
	/** What a person reviews, once the task settled: never while it runs or waits. */
	const review = $derived(settledReview(t));
	// The local note that a card was answered only bridges an older hostd that keeps the task parked; it goes with the state.
	$effect(() => {
		if (t.state !== "waiting_action") chat.forgetAnswered(t.id);
	});

	// ─── the crewmate's own question (`task.ask`, hostd's `ask_user`) ───
	/** What was answered from here, until hostd's task says it (the answer is recorded a round trip later). */
	let sentAnswer = $state<{ id: string; kind: "key" | "text"; value: string } | undefined>();
	let answering = $state(false);
	const ask = $derived(t.ask);
	const answered = $derived(
		ask?.answered ??
			(ask ? chat.sentAnswers[ask.id] : undefined) ??
			(sentAnswer && sentAnswer.id === ask?.id ? sentAnswer : undefined),
	);
	/** The question is open: the agent is blocked on it, and nobody answered. */
	const asking = $derived(t.state === "running" && !!ask && !answered);
	const answerText = $derived(
		answered?.kind === "key"
			? (ask?.options.find((o) => o.key === answered.value)?.title ?? answered.value)
			: answered?.value,
	);
	async function answer(opts: { key?: string; text?: string }) {
		if (!ask || answering) return;
		answering = true;
		try {
			await crew.crewmateAnswer(ask.id, opts);
			delete chat.cardDrafts[`ask:${ask.id}`];
			sentAnswer =
				opts.key !== undefined
					? { id: ask.id, kind: "key", value: opts.key }
					: { id: ask.id, kind: "text", value: opts.text ?? "" };
		} catch (e) {
			toast.error(errText(e));
		} finally {
			answering = false;
		}
	}

	// ─── what it does right now ───
	const run = $derived(crew.runs[t.id]);
	/**
	 * The run as this view reads it: a call that somebody answered (here, or another person: hostd's `agent_approval_done`
	 * comes before the run's `approval_resolved`) is decided, so the thread never waits for an OK that was given.
	 */
	const viewRun = $derived.by(() => {
		if (!run || !run.approvals.some((a) => a.decision === undefined && answeredOf(a.req))) return run;
		const approvals = run.approvals.map((a) => {
			const answer = a.decision === undefined ? answeredOf(a.req) : undefined;
			return answer
				? { ...a, decision: answer.allow ? "allow" : "deny", source: "person", resolvedAt: answer.at }
				: a;
		});
		const stillHeld = approvals.some((a) => a.decision === undefined);
		return run.phase === "waiting" && run.waitingOn === "call" && !stillHeld
			? { ...run, approvals, phase: "running" as const, waitingOn: undefined }
			: { ...run, approvals };
	});
	const line = $derived(
		workingLine({
			run: viewRun,
			heldTool: decided ? undefined : approval?.tool_name,
			asking,
			step: t.steps?.at(-1)?.text,
			stepAt: t.steps?.at(-1)?.ts,
			now,
			engine: engineLabel(engineIdOf(crewmate)),
		}),
	);
	/** Calls the run events say are held for you before the prompt itself has arrived (`pending_approval` follows). */
	const heldAhead = $derived(approval ? [] : pendingApprovals(viewRun));
	/** Calls answered from this view (an older server sends no run events): kept as rows once the prompt is gone. */
	let promptedTools = $state<Record<string, string>>({});
	$effect(() => {
		if (approval && !(approval.req in promptedTools)) {
			promptedTools = { ...promptedTools, [approval.req]: approval.tool_name };
		}
	});
	/** What was answered for `req`: here, or by another person (`crew.settledBy`). */
	const answeredOf = (req: string) => chat.answeredReqs[req] ?? crew.settledBy[req];
	const localAnswers = $derived(
		Object.entries(promptedTools).filter(
			([req]) =>
				req !== approval?.req &&
				answeredOf(req) &&
				!run?.approvals.some((a) => a.req === req && a.decision !== undefined),
		),
	);

	// ─── older tasks read their run when they come into view ───
	let row = $state<HTMLElement | undefined>();
	$effect(() => {
		if (!row) return;
		const read = () => crew.ensureRun(crewmate.id, t.id);
		if (typeof IntersectionObserver === "undefined") return read();
		const seen = new IntersectionObserver((entries) => {
			if (entries.some((e) => e.isIntersecting)) {
				read();
				seen.disconnect();
			}
		});
		seen.observe(row);
		return () => seen.disconnect();
	});

	// ─── the task's menu ───
	const settled = $derived(t.state === "done" || t.state === "failed" || t.state === "cancelled");
	const when = $derived(t.finished_at ?? t.started_at ?? t.ts);
	function copyId() {
		void navigator.clipboard
			.writeText(t.id)
			.then(() => marked("copied").success(m.crew_live_id_copied()))
			.catch((e) => toast.error(errText(e)));
	}
	function stop() {
		void chat.stop(t.id);
	}

	// ─── a queued task: remove it, or take it back to the message box ───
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
	const source = $derived(sourceLabel(t.source));
</script>

{#snippet avatar(face: boolean)}
	<span class="avatar">
		{#if face && groupStart}
			<CrewmateFace seed={crewmate.id} {look} state="idle" size={22} />
		{/if}
	</span>
{/snippet}

<div
	class="msg-row"
	bind:this={row}
	{@attach replyClicks}
	data-task-id={t.id}
	class:flash={chat.flashTask === t.id}
	class:group-start={groupStart}
>
	{#if t.trigger_event && TrigIcon}
		<div class="trigger-event" role="note">
			<span class="trigger-icon" aria-hidden="true"><TrigIcon size={14} /></span>
			<span class="trigger-summary">{t.trigger_event.summary}</span>
		</div>
	{/if}
	<div class="msg-out" in:msgOut>
		{#if (shared || byEndUser) && t.author}<AuthorLine author={t.author} {people} asked />{/if}
		<div class="bubble out ca-selectable">
			<Foldable
				open={chat.expandedResults.has(expandKey.prompt(t.id))}
				ontoggle={(on) => chat.setExpanded(expandKey.prompt(t.id), on)}
				max={220}
				text={t.prompt}
			/>
		</div>
		{#if ownerImages.length}
			<TaskImages attachments={ownerImages} taskId={t.id} crewmateId={crewmate.id} {hostKey} />
		{/if}
		{#if delegatedBy}
			<div class="msg-meta">· {delegatedBy}</div>
		{:else if source}
			<div class="msg-meta">· {source}</div>
		{/if}
		{#if t.read_only}
			<div class="msg-meta"><ReadOnlyChip /></div>
		{/if}
		{#if t.preparing}
			<!-- A first task on a big repo waited over a minute as a bare "Queued". -->
			<div class="msg-meta muted preparing">
				<span class="prep-dot" aria-hidden="true"></span>{m.crew_chat_task_message_downloading_preparing({
					preparing: t.preparing,
				})}
			</div>
		{:else if t.state === "queued"}
			<div class="msg-meta muted">
				{updating
					? m.crew_chat_waits_for_update({ server: updating })
					: queuedLabel(t, now) || m.crew_workspace_board_queued()}
			</div>
		{/if}
		{#if t.state === "queued"}
			<div class="queue-actions">
				<button
					type="button"
					class="queue-x"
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
				{#if t.stage?.after}
					<!-- The task it waits behind, brought into view. -->
					<Button size="sm" variant="ghost" onclick={() => (crew.focusTask = t.stage!.after!)}>
						{m.crew_chat_task_message_show_previous()}
					</Button>
				{/if}
			</div>
		{/if}
	</div>

	<!-- A choice/answer the user gave mid-task stays in the conversation: the crewmate's question, then the user's
	     pick as their own message. -->
	{#if card.pick}
		{#if t.action?.kind === "choose" || t.action?.kind === "input"}
			<div class="msg-in" in:msgIn>
				{@render avatar(false)}
				<div class="msg-in-body">
					<div class="bubble in">{t.action.kind === "choose" ? t.action.question : t.action.label}</div>
				</div>
			</div>
		{/if}
		<div class="msg-out" in:msgOut>
			{#if (shared || t.answer_by?.kind === "end_user") && t.answer_by}
				<AuthorLine author={answererAsAuthor(t.answer_by)} {people} device={t.answer_by.device} />
			{/if}
			<div class="bubble out ca-selectable">{card.pick}</div>
		</div>
	{/if}

	<!-- The same for the crewmate's own question once answered: it stays, with the answer under it. -->
	{#if ask && answered}
		<div class="msg-in ask-pair" in:msgIn>
			{@render avatar(false)}
			<div class="msg-in-body">
				<div class="bubble in ca-selectable">{ask.question}</div>
			</div>
		</div>
		<div class="msg-out" in:msgOut>
			{#if shared && ask.answered_by}
				<AuthorLine author={answererAsAuthor(ask.answered_by)} {people} device={ask.answered_by.device} />
			{/if}
			<div class="bubble out ca-selectable">{answerText}</div>
		</div>
	{/if}

	{#if t.state === "running"}
		<div class="msg-in working" class:group-start={groupStart} in:msgIn>
			{@render avatar(false)}
			<div class="msg-in-body">
				<!-- Same "dots gather, crewmate hops" as the onboarding. The line says what it really waits on or is doing:
				     your OK for a call, a question, delegated work, or its tool in plain words with its own clock. -->
				<CrewTyping
					seed={crewmate.id}
					{look}
					label={line.label}
					detail={fmtElapsed(now - (line.since ?? t.started_at ?? now))}
					paused={line.waiting || line.stalledSecs !== undefined}
				/>
				{#if line.stalledSecs !== undefined}
					<!-- hostd's watchdog heard nothing from the engine: never a spinner with no way out. -->
					<div class="stalled" role="status">
						{#if taskHasTerminal(crewmate, t)}
							<Button size="sm" variant="ghost" onclick={() => void openTaskTerminal(hostKey, crewmate, t)}>
								{m.crew_chat_task_message_open_terminal()}
							</Button>
						{/if}
						<Button size="sm" variant="ghost" disabled={chat.isStopping(t.id)} onclick={stop}>
							{chat.isStopping(t.id) ? m.crew_chat_header_stopping() : m.crew_chat_header_stop()}
						</Button>
					</div>
				{/if}
				<!-- Its work in the order it happened: tool rows, what it said (growing), the calls answered for it. -->
				<TaskTools taskId={t.id} steps={t.steps ?? []} title={t.title} running {now} />
				{#each localAnswers as [req, tool] (req)}
					<ApprovalRow
						{tool}
						decision={answeredOf(req).allow ? "allow" : "deny"}
						source="person"
						at={answeredOf(req).at}
						by={answeredOf(req).by}
						device={answeredOf(req).device}
					/>
				{/each}
				{#if waitingFor}
					<div class="msg-meta muted">{waitingFor}</div>
				{/if}
				{#if asking && ask}
					<div role="group" aria-label={m.crew_live_ask_from({ name: crewmate.name })}>
						<AskCard
							ask={{ id: ask.id, question: ask.question, options: ask.options, allow_text: ask.allow_text }}
							disabled={answering}
							bind:draft={chat.cardDrafts[`ask:${ask.id}`]}
							freeText={ask.allow_text !== false}
							onpick={(key) => void answer({ key })}
							onanswer={(text) => void answer({ text })}
						/>
					</div>
				{/if}
				{#each heldAhead as h (h.req)}
					<!-- The run events say a call is held before its prompt has reached this view. -->
					<div class="msg-meta held" role="status">
						{h.tool ? m.crew_live_waiting_ok({ tool: h.tool }) : m.crew_live_waiting_ok_call()}
					</div>
				{/each}
				{#if approval}
					<ApprovalPrompt
						{approval}
						answered={answeredOf(approval.req)}
						name={crewmate.name}
						{chat}
						{hostKey}
						onanswer={(pane, req, answer) => void chat.approval(pane, req, answer)}
					/>
				{/if}
			</div>
		</div>
	{:else if t.state === "done"}
		<div class="msg-in" class:group-start={groupStart} in:msgIn>
			{@render avatar(true)}
			<div class="msg-in-body">
				<TaskReply task={t} {chat} />
				<!-- With a review the captures are in its card (a gallery with a full-size viewer); only without it do they sit here. -->
				{#if agentImages.length && !review?.captures?.length}
					<TaskImages
						attachments={agentImages}
						taskId={t.id}
						crewmateId={crewmate.id}
						{hostKey}
						align="start"
					/>
				{/if}
				{#if review}<TaskReview
						{review}
						taskId={t.id}
						crewmateId={crewmate.id}
						{hostKey}
						watcher={prsCap ? crewmate : undefined}
					/>{/if}
				<TaskOutcome task={t} {crewmate} {hostKey} {chat} {now} />
				{#if t.read_only && t.read_only_refused}<ReadOnlyRefused task={t} {chat} />{/if}
			</div>
		</div>
	{:else if t.state === "failed"}
		<div class="msg-in" class:group-start={groupStart} in:msgIn>
			{@render avatar(true)}
			<div class="msg-in-body">
				<TaskOutcome task={t} {crewmate} {hostKey} {chat} {now} />
				{#if t.read_only && t.read_only_refused}<ReadOnlyRefused task={t} {chat} />{/if}
				{#if review}<TaskReview {review} taskId={t.id} crewmateId={crewmate.id} {hostKey} />{/if}
			</div>
		</div>
	{:else if t.state === "cancelled"}
		<div class="msg-in" class:group-start={groupStart} in:msgIn>
			{@render avatar(true)}
			<div class="msg-in-body">
				<div class="task-note">
					<X size={12} aria-hidden="true" />
					{t.error_code === STOPPED || t.error_code === ACCOUNTS_AT_LIMIT
						? taskError(t)
						: m.crew_chat_task_message_cancelled()}
				</div>
				<PartialReply taskId={t.id} {chat} />
				<WorkedFold
					taskId={t.id}
					steps={t.steps ?? []}
					title={t.title}
					durationMs={workedMs(t)}
					{now}
					keepText
				/>
				{#if review}<TaskReview {review} taskId={t.id} crewmateId={crewmate.id} {hostKey} />{/if}
				<TaskRetryActions task={t} {crewmate} {hostKey} {chat} />
			</div>
		</div>
	{:else if t.state === "unknown"}
		<div class="msg-in" class:group-start={groupStart} in:msgIn>
			{@render avatar(true)}
			<div class="msg-in-body">
				<div class="task-note">{m.crew_unknown_update()}</div>
			</div>
		</div>
	{:else if card.live && t.action}
		<div class="msg-in" class:group-start={groupStart} in:msgIn>
			{@render avatar(true)}
			<div class="msg-in-body">
				<TaskActionCard
					action={t.action}
					taskId={t.id}
					crewmateId={crewmate.id}
					crewmateName={crewmate.name}
					{hostKey}
					attachments={t.attachments}
					forEndUser={t.for_end_user}
					{chat}
				/>
				{#if approval}
					<!-- The call is held and nothing runs meanwhile: it is answered here, on the task it belongs to. -->
					<ApprovalPrompt
						{approval}
						answered={answeredOf(approval.req)}
						name={crewmate.name}
						{chat}
						{hostKey}
						onanswer={(pane, req, answer) => void chat.approval(pane, req, answer)}
					/>
				{/if}
			</div>
		</div>
	{/if}

	{#if t.needs || t.ended_because || t.deliveries || t.outcome === "quiet"}
		<div class="msg-in">
			<div class="msg-in-body">
				<TaskNotes task={t} {crewmate} {hostKey} />
			</div>
		</div>
	{/if}

	{#if t.state !== "queued" && when}
		<time class="msg-time" datetime={new Date(when).toISOString()}>{fmtTime(when)}</time>
	{/if}

	<div class="msg-toolbar">
		<!-- A finished task's reply is copied from its card (the whole reply); here, the request of any other. -->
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
				<DropdownMenuItem variant="destructive" disabled={chat.isStopping(t.id)} onclick={stop}>
					{#snippet icon()}<Square />{/snippet}
					{chat.isStopping(t.id) ? m.crew_chat_header_stopping() : m.crew_chat_header_stop()}
				</DropdownMenuItem>
			{/if}
		</DropdownMenu>
	</div>
</div>

<style>
	.stalled {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin: 0 0 2px;
	}
	/* msg-row wraps user + crewmate bubbles for a single task */
	.msg-row {
		position: relative;
		display: flex;
		flex-direction: column;
	}
	.msg-row.flash {
		animation: task-flash 1.6s ease-out;
		border-radius: 12px;
	}
	@keyframes task-flash {
		0%,
		30% {
			background: color-mix(in oklab, var(--ca-brand-main) 16%, transparent);
		}
		100% {
			background: transparent;
		}
	}
	.msg-meta {
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin-top: 2px;
		padding: 0 4px;
	}
	.msg-meta.preparing {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	.prep-dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--ca-brand-main);
		animation: prep-pulse 1.2s ease-in-out infinite;
	}
	@keyframes prep-pulse {
		50% {
			opacity: 0.3;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.prep-dot {
			animation: none;
		}
	}
	.trigger-event {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 3px 16px 3px 28px;
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin-top: 8px;
	}
	.trigger-icon {
		font-size: 12px;
		flex: none;
	}
	.trigger-summary {
		font-style: italic;
	}

	/* ─── hover toolbar ──────────────────────────────────────── */
	.msg-toolbar {
		position: absolute;
		top: -10px;
		right: 8px;
		display: none;
		background: var(--ca-surface-overlay, #2a2a2a);
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		padding: 2px 4px;
		gap: 2px;
		flex-direction: row;
		align-items: center;
		z-index: 10;
		box-shadow: 0 2px 8px rgb(0 0 0 / 0.2);
	}
	.msg-row:hover .msg-toolbar,
	.msg-row:focus-within .msg-toolbar {
		display: flex;
	}
	.msg-meta.held {
		display: flex;
		align-items: center;
		color: color-mix(in oklab, var(--ca-semantic-warning) 80%, var(--ca-text-primary));
	}
	.queue-actions {
		display: flex;
		align-items: center;
		gap: 2px;
		margin-top: 2px;
	}
	.queue-x {
		all: unset;
		box-sizing: border-box;
		width: 24px;
		height: 24px;
		border-radius: 6px;
		display: flex;
		align-items: center;
		justify-content: center;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.queue-x:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.queue-x:disabled {
		opacity: 0.5;
	}
	.queue-x:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.tb-btn {
		all: unset;
		box-sizing: border-box;
		width: 26px;
		height: 26px;
		border: none;
		background: none;
		border-radius: 5px;
		color: var(--ca-text-secondary);
		cursor: default;
		font-size: 14px;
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
