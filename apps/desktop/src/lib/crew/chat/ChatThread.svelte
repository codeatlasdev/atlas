<script lang="ts">
	/**
	 * ChatThread — the scrolling list of tasks, oldest first: date separators, the "NEW" unread divider, the
	 * messages still on their way (or not sent), the crewmate's hello when there is nothing yet, a skeleton while it
	 * loads, and the "Jump to present" pill when scrolled up. Each task is a TaskMessage. The thread is a log for a
	 * screen reader that is told only of replies that settled (`chat.announcement`), never of text as it streams.
	 */
	import { onMount } from "svelte";
	import { ArrowDown } from "@lucide/svelte";
	import { Skeleton } from "@codeatlasdev/ui";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { groupTasks } from "#lib/crew/crewLogic.ts";
	import { projectName } from "#lib/crew/projectRef.ts";
	import { startersFor } from "./starters.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import TaskMessage from "./TaskMessage.svelte";
	import { fmtDate, needsDateSeparator } from "./taskView.ts";
	import { triggerIcon } from "#lib/crew/settings/triggerIcons.ts";
	import "./chat.css";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		/** Tasks oldest first. */
		tasks: CrewmateTask[];
		loading: boolean;
		crewmate: Crewmate;
		hostKey: string;
		chat: ChatState;
		/** Index of the first task newer than the last time the user looked, or -1. */
		unreadIdx: number;
		now: number;
		onterminal: () => void;
	}

	let { tasks, loading, crewmate, hostKey, chat, unreadIdx, now, onterminal }: Props = $props();

	const grouped = $derived(groupTasks(tasks));
	const pending = $derived(chat.pending);

	/** Three ways to begin, from what the crewmate is for and what it works on; a chip fills the box and never sends. */
	const starters = $derived(startersFor(crewmate.role, projectName(crewmate.project)));

	function start(text: string) {
		chat.prompt = text;
		chat.focusComposer();
	}

	// The thread loads after the chat opens (CrewmateView), so the tasks that arrived first had no list to follow.
	onMount(() => chat.followBottom(true));
</script>

<div
	class="thread"
	role="log"
	aria-live="off"
	bind:this={chat.threadEl}
	onscroll={() => chat.onThreadScroll()}
	aria-label={m.crew_chat_thread_task_history()}
>
	<div class="thread-content" {@attach (el) => chat.observeContent(el)}>
		{#if tasks.length === 0 && pending.length === 0}
			{#if loading}
				<div class="loading" aria-busy="true" role="status" aria-label={m.crew_conv_thread_loading()}>
					<!-- The shape of a conversation (your message, then the crewmate's reply beside its face) rather than
					     bare bars, so the thread does not change shape when the tasks arrive. -->
					{#each [{ out: "38%", lines: ["72%", "54%"] }, { out: "26%", lines: ["64%"] }] as turn, i (i)}
						<div class="sk-out"><Skeleton variant="rounded" height={34} width={turn.out} /></div>
						<div class="sk-in">
							<Skeleton variant="circular" width={30} height={30} />
							<div class="sk-lines">
								{#each turn.lines as w, j (j)}<Skeleton variant="rounded" height={16} width={w} />{/each}
							</div>
						</div>
					{/each}
				</div>
			{:else}
				<div class="empty-thread">
					<CrewmateFace seed={crewmate.id} look={crewmate.look} state="idle" size={72} track />
					<p class="hello">{m.crew_conv_hello({ name: crewmate.name })}</p>
					{#if crewmate.role.trim()}
						<p class="role">{m.crew_conv_my_job({ role: crewmate.role.trim() })}</p>
					{/if}
					<p class="intro">{m.crew_conv_intro()}</p>
					<ul class="starters" aria-label={m.crew_conv_starters_label()}>
						{#each starters as text (text)}
							<li><button class="starter" onclick={() => start(text)}>{text}</button></li>
						{/each}
					</ul>
				</div>
			{/if}
		{:else}
			{#each tasks as t, i (t.id)}
				{#if i === unreadIdx}
					<div class="unread-divider" role="separator">
						<span class="unread-label">{m.crew_chat_thread_new()}</span>
					</div>
				{/if}
				{#if needsDateSeparator(tasks, !!grouped[i]?.groupStart, i)}
					<div class="msg-ts">{fmtDate(t.ts)}</div>
				{/if}
				<TaskMessage
					task={t}
					{crewmate}
					{hostKey}
					{chat}
					{now}
					groupStart={!!grouped[i]?.groupStart}
					triggerIcon={t.trigger_event ? triggerIcon(t.trigger_event.kind) : undefined}
					{onterminal}
				/>
			{/each}
			{#each pending as p (p.id)}
				<div class="msg-out pending-send" data-pending={p.state}>
					<div class="bubble out ca-selectable" class:sending={p.state === "sending"}>{p.prompt}</div>
					{#if p.images > 0}
						<div class="msg-meta">{m.crew_conv_images({ count: p.images })}</div>
					{/if}
					{#if p.state === "sending"}
						<div class="msg-meta">{m.crew_conv_sending()}</div>
					{:else}
						<div class="not-sent" role="alert">
							<span class="not-sent-label">{m.crew_conv_not_sent()}</span>
							{#if p.error}<span class="not-sent-why">{p.error}</span>{/if}
							<button class="not-sent-act" onclick={() => void chat.retryPending(p.id)}>
								{m.common_action_retry()}
							</button>
							<button class="not-sent-act" onclick={() => chat.edit(p.id)}>{m.common_action_edit()}</button>
						</div>
					{/if}
				</div>
			{/each}
		{/if}
	</div>
</div>

<div class="sr-only" role="status" aria-live="polite">{chat.announcement}</div>

{#if chat.jumpVisible}
	<div class="jump-present" role="status">
		<button class="jump-btn" onclick={() => chat.jumpToBottom()}>
			{m.crew_chat_thread_jump_to_present()}
			<ArrowDown size={12} aria-hidden="true" />
		</button>
	</div>
{/if}

<style>
	/* The one child of the thread: what the observer watches to keep to the bottom while it grows. */
	.thread-content {
		flex: 1 0 auto;
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
	}
	.empty-thread {
		margin: auto;
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		padding: 40px 0;
		text-align: center;
	}
	.hello {
		margin: 8px 0 0;
		font-size: 17px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.role,
	.intro {
		margin: 0;
		font-size: 14px;
		color: var(--ca-text-secondary);
	}
	.starters {
		list-style: none;
		margin: 14px 0 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 8px;
		max-width: 560px;
	}
	.starter {
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised, transparent);
		color: var(--ca-text-primary);
		border-radius: 16px;
		padding: 6px 12px;
		font-size: 12.5px;
		cursor: default;
	}
	.starter:hover {
		border-color: var(--crew, var(--ca-brand-main));
	}
	.loading {
		display: flex;
		flex-direction: column;
		gap: 14px;
		padding: 16px 0;
	}
	.sk-out {
		display: flex;
		justify-content: flex-end;
	}
	.sk-in {
		display: flex;
		align-items: flex-start;
		gap: 10px;
	}
	.sk-lines {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.sending {
		opacity: 0.62;
	}
	.msg-meta {
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin-top: 2px;
		padding: 0 4px;
		text-align: right;
	}
	.not-sent {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 4px;
		font-size: 12px;
	}
	.not-sent-label {
		color: var(--ca-semantic-error, #e03131);
		font-weight: 600;
	}
	.not-sent-why {
		color: var(--ca-text-secondary);
	}
	.not-sent-act {
		border: none;
		background: none;
		padding: 0;
		font-size: 12px;
		color: var(--ca-brand-main);
		text-decoration: underline;
		cursor: default;
	}
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
	.msg-ts {
		text-align: center;
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin: 12px 0;
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.msg-ts::before,
	.msg-ts::after {
		content: "";
		flex: 1;
		height: 0.5px;
		background: var(--ca-outline-subtle);
	}
	.unread-divider {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 12px 16px;
		color: var(--ca-semantic-error, #e03131);
	}
	.unread-divider::before,
	.unread-divider::after {
		content: "";
		flex: 1;
		height: 1px;
		background: var(--ca-semantic-error, #e03131);
		opacity: 0.5;
	}
	.unread-label {
		font-size: 10.5px;
		font-weight: 700;
		letter-spacing: 0.05em;
	}
	.jump-present {
		position: absolute;
		bottom: 130px;
		left: 50%;
		transform: translateX(-50%);
		z-index: 20;
		pointer-events: none;
	}
	.jump-btn {
		pointer-events: all;
		background: var(--ca-brand-main);
		color: var(--ca-surface-base);
		border: none;
		border-radius: 20px;
		padding: 5px 14px;
		font-size: 12px;
		cursor: default;
		box-shadow: 0 2px 8px rgb(0 0 0 / 0.3);
	}
</style>
