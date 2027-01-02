<!--
	The turns of a conversation as rows: what was sent, the header, work, words, cards and the one live line. A place
	gives its own actions for the cards; what was opened stays open when a row leaves the window.
-->
<script lang="ts">
	import { ChevronRight } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import type { Snippet } from "svelte";
	import { untrack } from "svelte";
	import { SvelteSet } from "svelte/reactivity";
	import { m } from "#lib/i18n/m.ts";
	import AgentMessage from "./AgentMessage.svelte";
	import AnswerRow from "./AnswerRow.svelte";
	import { answerKeys, createKept } from "./answers.ts";
	import ApprovalCard from "./ApprovalCard.svelte";
	import CommandOutput from "./CommandOutput.svelte";
	import CallRow from "./CallRow.svelte";
	import ChildRow from "./ChildRow.svelte";
	import ErrorNote from "./ErrorNote.svelte";
	import { inView } from "./inView.ts";
	import LiveRow from "./LiveRow.svelte";
	import MessageText from "./MessageText.svelte";
	import type { ChildItem } from "./model.ts";
	import PlanList from "./PlanList.svelte";
	import QuestionCard from "./QuestionCard.svelte";
	import ResultCard from "./ResultCard.svelte";
	import { createRows, type Row, type TurnData } from "./rows.ts";
	import type { Anchor } from "./scroll.ts";
	import SentMessage from "./SentMessage.svelte";
	import Stage from "./Stage.svelte";
	import TerminalBand from "./TerminalBand.svelte";
	import { banded } from "./terminalBand.ts";
	import Strip from "./Strip.svelte";
	import Transcript from "./Transcript.svelte";
	import TrustCard from "./TrustCard.svelte";
	import TurnHeader from "./TurnHeader.svelte";
	import { viewTurn, type Block, type Header, type TurnView, type ViewOptions } from "./view.ts";
	import WorkGroup from "./WorkGroup.svelte";
	import { duration, headerText, liveText, noticeText } from "./words.ts";

	export interface ThreadActions {
		openChild?: ((child: ChildItem) => void) | undefined;
		pick?: ((turn: string, key: string) => void) | undefined;
		/** Several options of one question. */
		pickMany?: ((turn: string, keys: string[]) => void) | undefined;
		retry?: ((turn: string) => void) | undefined;
		edit?: ((turn: string) => void) | undefined;
		continue?: ((turn: string) => void) | undefined;
		trust?: ((turn: string, yes: boolean) => void) | undefined;
		/** The same session in a terminal, and Stop: the ways out of an engine that says nothing. */
		terminal?: (() => void) | undefined;
		stop?: (() => void) | undefined;
	}
	/** What a place draws inside the cards: what a held call is for, its own buttons, the way out of a failure. */
	export interface ThreadSnippets {
		/** The place's own rows around a turn whose input says `before` / `after`. */
		turnBefore?: Snippet<[string]> | undefined;
		turnAfter?: Snippet<[string]> | undefined;
		/** What stands where the input's `marks` say. */
		mark?: Snippet<[string]> | undefined;
		/** Replaces the card of a call still held; the receipt of an answered one stays. */
		approval?: Snippet<[string, string]> | undefined;
		errorActions?: Snippet<[string]> | undefined;
	}

	let {
		turns,
		options = {},
		actions = {},
		snippets = {},
		answeredBy,
		place,
		transcript = $bindable(),
		announces = false,
		fromTop = false,
		onplan,
		onrows,
	}: {
		turns: readonly TurnData[];
		options?: ViewOptions | undefined;
		actions?: ThreadActions | undefined;
		snippets?: ThreadSnippets | undefined;
		/** The name of who answered a held call. */
		answeredBy?: ((turn: string, req: string) => string | undefined) | undefined;
		place?: Anchor[] | undefined;
		transcript?: ReturnType<typeof Transcript> | undefined;
		/** Says the end of a turn and its answer to a screen reader, for a place that does not itself. */
		announces?: boolean | undefined;
		/** A short thread starts at the top: nothing is written under it. */
		fromTop?: boolean | undefined;
		/** Whether the newest turn's plan is on screen. */
		onplan?: ((seen: boolean) => void) | undefined;
		/** Which helpers and jobs have their row on screen. */
		onrows?: ((id: string, seen: boolean) => void) | undefined;
	} = $props();

	const latest = $derived(turns.at(-1)?.input.id);
	const planSeen = inView((seen) => onplan?.(seen));

	const rowsOf = createRows();
	const open = new SvelteSet<string>();
	const rows = $derived(banded(rowsOf(turns, options), turns, open));
	const answers = $derived(answerKeys(rows));
	const lastAnswer = $derived([...answers].at(-1));
	const keptOf = createKept();
	const kept = $derived(keptOf(rows));
	function toggle(key: string) {
		transcript?.hold();
		if (!open.delete(key)) open.add(key);
	}

	// A screen reader hears what needs the person, then the end of a turn and its answer; never each call. The log itself
	// stays quiet.
	const last = $derived(rows.at(-1));
	const waits = $derived(
		last?.kind === "live" && (last.live.kind === "needs" || last.live.kind === "offline")
			? liveText(last.live, Date.now())
			: "",
	);
	/** The turn seen running: only its end is news, not the turns of a conversation just opened. */
	let running: string | undefined;
	let ended = $state("");
	$effect(() => {
		const data = turns.at(-1);
		if (!announces || !data) return;
		const view = viewTurn(data.turn, data.input, options);
		if (view.live) {
			running = view.id;
			ended = "";
		} else if (running === view.id) {
			running = undefined;
			ended = untrack(() => endOf(view));
		}
	});
	function endOf(view: TurnView) {
		const blocks = view.blocks;
		const fold = blocks.find((b) => b.kind === "fold");
		const header: Header | undefined =
			fold && view.header?.state === "worked"
				? { state: "worked", ...(fold.ms === undefined ? {} : { ms: fold.ms }) }
				: view.header;
		const answer = blocks.findLast((b) => b.kind === "message");
		return [header && headerText(header, Date.now()), answer?.item.text].filter(Boolean).join(". ");
	}
</script>

<Transcript bind:this={transcript} items={rows} {place} {fromTop} keep={kept}>
	{#snippet row(r)}
		{@render drawn(r)}
	{/snippet}
</Transcript>
<div class="sr" aria-live="polite">{waits || ended}</div>

{#snippet drawn(r: Row)}
	{#if r.kind === "header"}
		<TurnHeader header={r.header} />
	{:else if r.kind === "band"}
		<TerminalBand band={r.band} open={open.has(r.key)} ontoggle={() => toggle(r.key)} />
	{:else if r.kind === "live"}
		<LiveRow live={r.live} onterminal={actions.terminal} onstop={actions.stop} />
	{:else}
		{@render block(r.block, r.turn, r.key)}
	{/if}
{/snippet}

{#snippet block(b: Block, turn: string, key: string)}
	{#if b.kind === "message"}
		<MessageText text={b.item.text} streaming={!b.item.settled} />
		{#if answers.has(key)}
			<AnswerRow
				text={turns.find((t) => t.input.id === turn)?.input.whole ?? b.item.text}
				{turns}
				last={key === lastAnswer}
			/>
		{/if}
	{:else if b.kind === "group"}
		<WorkGroup id={key} calls={b.calls} counts={b.counts} failed={b.failed} {open} ontoggle={toggle} />
		{#if b.pictures}<Strip pictures={b.pictures} />{/if}
	{:else if b.kind === "call"}
		<CallRow call={b.call} open={open.has(key)} ontoggle={() => toggle(key)} />
		{#if b.pictures}<Strip pictures={b.pictures} />{/if}
	{:else if b.kind === "strip"}
		<Strip pictures={b.pictures} />
	{:else if b.kind === "stage"}
		<Stage pictures={b.pictures} history={b.history} origin={b.origin} target={b.target} />
	{:else if b.kind === "fold"}
		<button type="button" class="fold" aria-expanded={open.has(key)} onclick={() => toggle(key)}>
			{#if b.ms !== undefined}<span>{m.chat_worked_for({ time: duration(b.ms) })}</span>
				<span aria-hidden="true">·</span>{/if}
			<span>{m.chat_steps({ count: b.steps })}</span>
			<span class="chev" class:open={open.has(key)} aria-hidden="true"><ChevronRight size={13} /></span>
		</button>
		{#if open.has(key)}
			<div class="folded">
				{#each b.blocks as inner (inner.key)}
					{@render block(inner, turn, `${key}/${inner.key}`)}
				{/each}
			</div>
		{/if}
	{:else if b.kind === "sent"}
		<SentMessage
			sent={b.sent}
			open={open.has(key)}
			ontoggle={() => toggle(key)}
			joined={b.joined}
			onretry={actions.retry && (() => actions.retry!(turn))}
			onedit={actions.edit && (() => actions.edit!(turn))}
		/>
	{:else if b.kind === "child"}
		<div {@attach onrows && inView((seen) => onrows(b.item.id, seen))}>
			<ChildRow item={b.item} now={b.now} said={b.said} onopen={actions.openChild} />
		</div>
	{:else if b.kind === "before"}
		{@render snippets.turnBefore?.(turn)}
	{:else if b.kind === "mark"}
		{@render snippets.mark?.(b.id)}
	{:else if b.kind === "after"}
		{@render snippets.turnAfter?.(turn)}
	{:else if b.kind === "approval" && b.item.decision === undefined && snippets.approval}
		{@render snippets.approval(turn, b.item.id)}
	{:else if b.kind === "approval"}
		<ApprovalCard item={b.item} subject={b.subject} who={answeredBy?.(turn, b.item.id)} />
	{:else if b.kind === "question"}
		<QuestionCard
			ask={b.ask}
			open={b.open}
			cut={b.cut}
			unanswered={b.unanswered}
			onpick={actions.pick && ((k) => actions.pick!(turn, k))}
			onpickmany={actions.pickMany && ((keys) => actions.pickMany!(turn, keys))}
		/>
	{:else if b.kind === "notice" && b.item.code === "command_output"}
		<CommandOutput text={b.item.params.text ?? ""} />
	{:else if b.kind === "notice" && b.item.code === "heard"}
		<!-- omp's own agents, which no mail knows. -->
		<AgentMessage
			from={{ kind: "agent", name: b.item.params.from ?? "", engine: "omp" }}
			text={b.item.params.message ?? ""}
			at={b.item.at}
			open={open.has(key)}
			ontoggle={() => toggle(key)}
		/>
	{:else if b.kind === "notice" && b.item.code === "advisor"}
		{@const level = b.item.params.severity}
		<aside class="advice" data-severity={level}>
			<b
				>{level === "blocker"
					? m.chat_advisor_blocker()
					: level === "concern"
						? m.chat_advisor_concern()
						: m.chat_advisor()}</b
			>
			<MessageText text={b.item.params.note ?? ""} />
		</aside>
	{:else if b.kind === "notice"}
		<div class="notice">{noticeText(b.item.code, b.item.params)}</div>
	{:else if b.kind === "plan"}
		<div {@attach turn === latest ? planSeen : undefined}><PlanList items={b.items} /></div>
	{:else if b.kind === "files"}
		<ResultCard block={b} {turn} />
	{:else if b.kind === "trust"}
		<TrustCard trust={b.trust} onanswer={actions.trust && ((yes) => actions.trust!(turn, yes))} />
	{:else if b.kind === "cut"}
		{@const again = b.unconfirmed && actions.retry}
		<div class="cut">
			<span>{again ? m.chat_cut_unconfirmed() : m.chat_cut_title()}</span>
			<span class="ways">
				{#if again}<Button size="sm" onclick={() => actions.retry!(turn)}>{m.chat_send_again()}</Button>{/if}
				{#if actions.continue}<Button
						size="sm"
						variant={again ? "ghost" : "filled"}
						tone={again ? "neutral" : "brand"}
						onclick={() => actions.continue!(turn)}>{m.common_action_continue()}</Button
					>{/if}
			</span>
		</div>
	{:else if b.kind === "error"}
		<ErrorNote
			title={b.error.title}
			detail={b.error.detail}
			actions={snippets.errorActions && errorActions}
		/>
		{#snippet errorActions()}{@render snippets.errorActions!(turn)}{/snippet}
	{/if}
{/snippet}

<style>
	.fold {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 4px 0;
		border: 0;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		background: none;
		font: inherit;
		font-size: 12.5px;
		font-variant-numeric: tabular-nums;
		text-align: left;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.fold:hover {
		color: var(--ca-text-primary);
	}
	.chev {
		display: grid;
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open {
		transform: rotate(90deg);
	}
	.folded {
		padding: 4px 0;
		animation: unfold 200ms ease-out;
	}
	@keyframes unfold {
		from {
			opacity: 0;
			transform: translateY(-4px);
		}
	}
	.advice {
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
		padding: 4px 0 4px 11px;
		border-left: 2px solid var(--ca-outline-default);
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.advice[data-severity="concern"] {
		border-left-color: var(--ca-semantic-warning);
	}
	.advice[data-severity="blocker"] {
		border-left-color: var(--ca-semantic-error);
	}
	.notice {
		padding: 2px 0;
		text-align: center;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.cut {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 10px 14px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 26%, transparent);
		border-radius: 12px;
		font-size: 13px;
	}
	.ways {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
</style>
