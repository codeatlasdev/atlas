<script lang="ts">
	/**
	 * BoardCard — one task on the board; clicking it opens the chat at that task. Its actions sit under it (on hover or
	 * focus, always for a task that needs you): Cancel a queued or working task, Retry a failed or cancelled one, and the
	 * answers of its attention entry (Allow / Deny, Dismiss...), so nothing needs the chat just to say yes.
	 */
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { causeText } from "#lib/crew/chat/taskNotes.ts";
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { AttentionEntry } from "#lib/crew/attention.ts";
	import AttentionActions from "#lib/crew/board/AttentionActions.svelte";
	import { cancelTask } from "#lib/crew/board/attentionActions.ts";
	import ReadOnlyChip from "#lib/crew/chat/ReadOnlyChip.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { faceOf } from "#lib/crew/crewmateFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import { heldLine } from "#lib/crew/taskState.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import { workingLabel } from "#lib/crew/stepPhrase.ts";
	import { actionLabel, elapsed, finishedLabel } from "#lib/crew/board/boardText.ts";
	import { attentionTitle } from "#lib/crew/run/attentionText.ts";
	import { heldCall } from "#lib/crew/run/heldCall.ts";
	import type { BoardCard, ColumnId } from "#lib/crew/board.ts";
	import { type DelegationLookup, delegatedByLine, waitingForLine } from "#lib/crew/delegation.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		card,
		column,
		now,
		onopen,
		lookup,
		entry,
	}: {
		card: BoardCard;
		column: ColumnId;
		now: number;
		onopen: () => void;
		lookup: DelegationLookup;
		/** What the attention list says about this task, when it lists it. */
		entry?: AttentionEntry;
	} = $props();

	const held = $derived(entry && heldCall(entry, card.crewmate));
	/** Where a delegated task comes from, and what a task that delegated waits for (#694). */
	const delegatedBy = $derived(delegatedByLine(card.task, lookup));
	const waitingFor = $derived(waitingForLine(card.task, lookup));
	/** The crewmate's presence in the vocabulary of the sidebar and the chat header; `now` keeps a quiet one turning stale. */
	const live = $derived(crewPresence(card.hostKey, card.crewmate, { now }));

	const canCancel = $derived(column === "queued" || column === "working");
	/** Retry sends the same words again: a task with images the person sent is retried in the chat, where they come along. */
	const canRetry = $derived(
		(card.failed || card.cancelled) && !(card.task.attachments ?? []).some((a) => a.source !== "agent"),
	);
	let busy = $state<"cancel" | "retry" | null>(null);

	async function run(what: "cancel" | "retry", work: () => Promise<unknown>) {
		if (busy) return;
		busy = what;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = null;
		}
	}

	// The board reads the task again when hostd pushes its change.
	const cancel = () => run("cancel", () => cancelTask(card.hostKey, card.crewmate.id, card.task.id));
	const retry = () =>
		run("retry", async () => {
			await crew.sendTask(
				card.task.prompt,
				[],
				!!card.task.ui,
				false,
				{ hostKey: card.hostKey, crewmateId: card.crewmate.id },
				undefined,
				!!card.task.read_only,
			);
			marked("sent").success(m.crew_run_board_retry_sent({ name: card.crewmate.name }));
		});

	const queued = $derived(column === "queued" ? heldLine(card.task, now) : "");
</script>

<div
	class="card"
	class:card--failed={card.failed}
	class:card--cancelled={card.cancelled}
	class:card--needs-you={column === "needs_you"}
	class:card--always={column === "needs_you"}
>
	<button class="main" aria-label="{card.crewmate.name}: {card.title ?? card.task.prompt}" onclick={onopen}>
		<span class="card-head">
			<span class="card-face">
				<CrewmateFace
					seed={card.crewmate.id}
					state={faceOf(card.crewmate.state)}
					size={22}
					look={card.crewmate.look}
				/>
				<span class="card-presence">
					<PresenceChip variant="dot" presence={live.presence} step={live.step} />
				</span>
			</span>
			<span class="card-name">{card.crewmate.name}</span>
			{#if card.task.read_only}<ReadOnlyChip compact />{/if}

			{#if column === "working"}
				<span class="card-elapsed">{elapsed(card.task.started_at, now)}</span>
			{/if}

			{#if column === "done" || card.failed}
				<span class="card-time">{finishedLabel(card.task.finished_at, now)}</span>
				{#if card.failed}
					<span class="badge badge--error">{m.crew_chat_task_message_failed()}</span>
				{:else if card.cancelled}
					<span class="badge badge--muted">{m.crew_chat_task_message_cancelled()}</span>
				{/if}
			{/if}
		</span>

		<!-- The work as the agent named it; the message only until it has a name. -->
		<span class="card-prompt">{card.title ?? card.task.prompt}</span>

		{#if card.failed && card.task.ended_because && causeText(card.task.ended_because)}
			<span class="card-link">{causeText(card.task.ended_because)}</span>
		{/if}

		{#if delegatedBy}
			<span class="card-link">{delegatedBy}</span>
		{/if}
		{#if waitingFor}
			<span class="card-link card-link--waiting">{waitingFor}</span>
		{/if}

		{#if column === "working"}
			<span class="card-step">
				{workingLabel(card.task.steps?.at(-1)?.text, card.task.steps?.at(-1)?.ts, now)}
			</span>
		{/if}

		{#if queued}
			<span class="card-step">{queued}</span>
		{/if}

		{#if column === "needs_you"}
			<span class="card-action" class:whole={!!held}>
				{entry ? attentionTitle(entry, card.task, held) : actionLabel(card)}
			</span>
		{/if}
	</button>

	{#if canCancel || canRetry || entry}
		<div class="actions">
			{#if entry}
				<AttentionActions hostKey={card.hostKey} {entry} {held} {onopen} />
			{/if}
			{#if canCancel}
				<Button
					size="sm"
					variant="ghost"
					loading={busy === "cancel"}
					disabled={busy !== null}
					onclick={() => void cancel()}
				>
					{m.common_action_cancel()}
				</Button>
			{/if}
			{#if canRetry}
				<Button
					size="sm"
					variant="ghost"
					loading={busy === "retry"}
					disabled={busy !== null}
					onclick={() => void retry()}
				>
					{m.common_action_retry()}
				</Button>
			{/if}
		</div>
	{/if}
</div>

<style>
	.card {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 9px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-raised, var(--ca-surface-sunken));
		text-align: left;
		width: 100%;
		box-sizing: border-box;
		transition:
			background 120ms ease,
			border-color 120ms ease;
	}

	.main {
		all: unset;
		box-sizing: border-box;
		display: flex;
		flex-direction: column;
		gap: 5px;
		width: 100%;
		min-width: 0;
		cursor: default;
	}
	.main:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 3px;
		border-radius: 6px;
	}

	/* Cancel / Retry show for the card the pointer or the keyboard is on; the answers of a task that needs you stay. */
	.actions {
		display: none;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
	}
	.card:hover .actions,
	.card:focus-within .actions,
	.card--always .actions {
		display: flex;
	}

	.card:hover {
		background: var(--ca-vibrancy-fill);
		border-color: var(--ca-outline-subtle);
	}

	.card--failed {
		border-color: color-mix(in oklab, var(--ca-semantic-error) 40%, transparent);
	}

	.card--cancelled {
		opacity: 0.55;
	}

	/* Needs you column: give cards a subtle amber tint */
	.card--needs-you:not(.card--failed) {
		border-color: color-mix(in oklab, var(--ca-semantic-warning) 30%, transparent);
	}

	.card-head {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}

	.card-face {
		position: relative;
		flex: none;
		display: flex;
	}
	.card-presence {
		position: absolute;
		right: -4px;
		bottom: -4px;
		display: flex;
		transform: scale(0.85);
	}

	.card-name {
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		flex: 1;
		min-width: 0;
	}

	.card-elapsed {
		font-size: 10.5px;
		font-weight: 500;
		color: var(--ca-text-secondary);
		flex: none;
		font-variant-numeric: tabular-nums;
	}

	.card-time {
		font-size: 10.5px;
		color: var(--ca-text-disabled);
		flex: none;
		font-variant-numeric: tabular-nums;
	}

	.badge {
		font-size: 10px;
		font-weight: 600;
		padding: 1px 5px;
		border-radius: 4px;
		flex: none;
	}

	.badge--error {
		background: color-mix(in oklab, var(--ca-semantic-error) 15%, transparent);
		color: var(--ca-semantic-error);
	}

	.badge--muted {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-disabled);
	}

	.card-link {
		display: block;
		margin: 0;
		font-size: 10.5px;
		color: var(--ca-text-secondary);
	}

	.card-link--waiting {
		font-style: italic;
	}

	.card-prompt {
		font-size: 12px;
		color: var(--ca-text-primary);
		margin: 0;
		/* 2-line clamp */
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
		line-height: 1.45;
	}

	.card-step {
		display: block;
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.card-action {
		display: block;
		font-size: 11px;
		color: var(--ca-semantic-warning, var(--ca-text-secondary));
		margin: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* What is allowed here is read here, to its end. */
	.card-action.whole {
		white-space: normal;
		overflow-wrap: anywhere;
	}
</style>
