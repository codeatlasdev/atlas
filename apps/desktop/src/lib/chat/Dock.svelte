<!--
	What waits for the person, above the message box, one at a time: a held call or a question (several questions are one
	form with one confirmation). Keys are deaf for a moment after a card appears and while a key repeats; with the box
	empty 1 allows, 2 allows for the session, 3 denies; words written after the card appeared are the reason of a no, or
	the answer. A draft begun before queues as always.
-->
<script lang="ts" module>
	import type { Snippet } from "svelte";
	import type { Ask } from "#lib/projectChat/thread.ts";
	import type { Held } from "./ApprovalCard.svelte";

	export type { Ask };

	/** A card that waits, with what its place knows about it. */
	export type Waiting = Ask &
		Held & {
			/** A question that takes its options only: written words do not answer it. */
			options_only?: boolean | undefined;
			/** Words that are a message of their own to the place (a command of its box), not an answer. */
			passes?: ((text: string) => boolean) | undefined;
		};

	/** What the place answers with. A rejection keeps what was written in the box. */
	export interface Decisions {
		/** The cards that wait, oldest first. */
		asks: readonly Waiting[];
		cwd: string;
		/** The engine's name for a person. */
		engine: string;
		/** The folder and branch the acts happen in. */
		place?: string | undefined;
		allow: (req: string, always: boolean) => unknown;
		deny: (req: string, reason: string, images: Attachment[]) => unknown;
		reply: (ask: string, answers: Record<string, string[]>) => unknown;
		/** Absent where a question cannot be put aside. */
		dismiss?: ((ask: string) => unknown) | undefined;
		/** The place's own controls of a held call. */
		extra?: Snippet<[string]> | undefined;
		trailing?: Snippet<[string]> | undefined;
		/** A card here is answered even where nothing can be sent: the right to answer is its own. */
		whenReadOnly?: boolean | undefined;
		/** Opens the file of a plan the card holds only the beginning of. */
		openFile?: ((path: string) => unknown) | undefined;
		/** Set while another chat waits for the person: goes to it. */
		next?: (() => void) | undefined;
	}
</script>

<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { untrack } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { modalOpen } from "#lib/modalOpen.ts";
	import { questionsOf } from "#lib/projectChat/thread.ts";
	import ApprovalCard from "./ApprovalCard.svelte";
	import type Composer from "./Composer.svelte";
	import type { Attachment } from "./draft.ts";
	import type { ApprovalItem } from "./model.ts";
	import { ownsKey } from "./ownKey.ts";
	import QuestionCard from "./QuestionCard.svelte";
	import type { TurnData } from "./rows.ts";
	import { readsAsYes } from "./yes.ts";
	import { heldCall } from "./view.ts";

	/** How long a new card ignores keys: what was being pressed was meant for something else. */
	const DEAF_MS = 300;

	let {
		decisions,
		turns,
		box,
	}: { decisions: Decisions; turns: readonly TurnData[]; box: ReturnType<typeof Composer> | undefined } =
		$props();

	const head = $derived(decisions.asks[0]);
	const id = $derived(head?.id);
	const found = $derived.by(() => {
		if (head?.kind !== "approval") return;
		for (let i = turns.length - 1; i >= 0; i--) {
			const items = turns[i]!.turn?.items ?? [];
			const item = items.find((x): x is ApprovalItem => x.kind === "approval" && x.id === head.id);
			if (!item) continue;
			return { item, call: heldCall(items, item.tool, item.ord, head.call_id) };
		}
	});
	/** The card even when its line was not replayed. */
	const item = $derived<ApprovalItem | undefined>(
		head?.kind === "approval"
			? (found?.item ?? { kind: "approval", id: head.id, ord: 0, tool: head.tool, expiresAt: 0, heldAt: 0 })
			: undefined,
	);

	const questions = $derived(head?.kind === "question" ? questionsOf(head) : []);
	let step = $state(0);
	let picked = $state<Record<string, string[]>>({});
	const at = $derived(questions[step]);
	const form = $derived(questions.length > 1);

	const isPlan = $derived(!!head?.plan || head?.tool === "ExitPlanMode");

	let since = 0;
	/** The card `draftBefore` was read for: once per card, and only once the box is there to be read. */
	let seen: string | undefined;
	/** The box held words when the card appeared: they are not an answer to it. */
	let draftBefore = $state(false);
	const written = () => {
		const now = box?.read();
		return !!now && (now.value !== "" || now.pictures > 0);
	};
	$effect(() => {
		void id;
		since = Date.now();
		step = 0;
		picked = {};
	});
	$effect(() => {
		if (!box || seen === id) return;
		seen = id;
		draftBefore = untrack(written);
	});
	/** The box changed. */
	export function draft(d: { text: string; images: unknown[] }) {
		if (!d.text && !d.images.length) draftBefore = false;
	}

	const back = () => box?.focus();
	function allow(always = false) {
		void decisions.allow(head!.id, always);
		back();
	}
	async function deny(reason = "", images: Attachment[] = []) {
		await decisions.deny(head!.id, reason, images);
		back();
	}
	function reply() {
		const answers = picked;
		return Promise.resolve(decisions.reply(head!.id, answers)).then(back);
	}
	function choose(values: string[]) {
		if (!at) return;
		picked = { ...picked, [at.id]: values };
		if (form) {
			step++;
			back();
			// The place says why it did not arrive; the card stays.
		} else void reply().catch(() => {});
	}
	function dismiss() {
		void decisions.dismiss!(head!.id);
		back();
	}

	/** Takes what Enter sends from the box, when it answers the card; `undefined` leaves it to the place. */
	export function send(text: string, images: Attachment[]): Promise<unknown> | undefined {
		if (!head || head.locked || draftBefore) return;
		if (head.kind === "approval") {
			const yes = isPlan || images.length ? undefined : readsAsYes(text);
			// What is not all on screen is allowed by its button only, and "yes, but…" is the person's to settle.
			if (yes === "maybe" || (yes && card?.unseen()))
				return Promise.reject(new Error(m.chat_decision_yes_button()));
			if (yes) return Promise.resolve(allow());
			return deny(text, images);
		}
		if (images.length || !at || head.passes?.(text)) return;
		// The numbers of options, written: "2", or "1 3" where several may be chosen.
		const keys = [...new Set(text.split(/[\s,]+/).filter(Boolean))].map((n) =>
			/^\d+$/.test(n) ? at.options?.[Number(n) - 1]?.label : undefined,
		);
		const numbered = keys.length && (keys.length === 1 || at.multi) && keys.every((k) => k !== undefined);
		if (!numbered && head.options_only) return;
		picked = { ...picked, [at.id]: numbered ? (keys as string[]) : [text] };
		if (!form) return reply();
		step++;
		return Promise.resolve();
	}

	/** What the empty box says it is for, while a call is held. */
	export function invites(): string | undefined {
		if (head?.kind !== "approval" || head.locked) return;
		if (isPlan) return m.chat_decision_changes();
		return head.takes_reason ? m.chat_decision_box_reason() : m.chat_decision_box_follows();
	}

	/** What Enter does with what is written now; `undefined`: what it always does. */
	export function says(text: string, pictures: number): string | undefined {
		if (!head) return;
		// The card says what writing does; Enter on an empty box does nothing.
		if (!text && !pictures) return m.chat_stop_hint({ key: m.common_keys_escape() });
		const key = kbd("enter");
		if (draftBefore || head.locked || head.passes?.(text) || (head.options_only && !/^[\d\s,]+$/.test(text)))
			return m.chat_decision_says_queues({ key });
		if (head.kind === "question") return pictures || !at ? undefined : m.chat_decision_says_answer({ key });
		if (isPlan) return m.chat_decision_says_changes({ key });
		const yes = pictures ? undefined : readsAsYes(text);
		if (yes === "maybe" || (yes && card?.unseen())) return m.chat_decision_yes_button();
		if (yes) return m.chat_decision_allow_key({ key });
		return head.takes_reason && !pictures
			? m.chat_decision_says_reason({ key })
			: m.chat_decision_says_follows({ key });
	}

	let root = $state<HTMLDivElement>();
	let card = $state<ApprovalCard>();
	/** Whether this press is for the card: in this conversation, on purpose, and not text for some field. */
	function takes(e: KeyboardEvent): boolean {
		if (e.isComposing || e.keyCode === 229 || e.repeat || e.altKey || e.shiftKey) return false;
		if (Date.now() - since < DEAF_MS || modalOpen() || !ownsKey(e, root) || root!.closest("[inert]"))
			return false;
		const on = e.target as HTMLElement;
		if (on.closest('[role="menu"], [role="listbox"], [role="dialog"]')) return false;
		if (!on.closest("input, textarea, [contenteditable]")) return true;
		// The message box, empty. Any other field keeps its keys.
		return !!on.closest(".composer") && !written();
	}

	function onkeydown(e: KeyboardEvent) {
		if (!head || head.locked) return;
		const enter = e.key === "Enter" && primaryKey(e);
		if (head.kind === "question") {
			if (!form || !takes(e)) return;
			if (enter && !at) void reply().catch(() => {});
			else if (e.key === "ArrowLeft" && step > 0 && !e.metaKey && !e.ctrlKey) step--;
			else return;
			e.preventDefault();
			return;
		}
		// Words written after the card are a reason for no: the key that allows must not send them as one.
		if (enter && !draftBefore && written() && ownsKey(e, root)) {
			e.preventDefault();
			e.stopPropagation();
			return;
		}
		if (!takes(e)) return;
		const plain = !e.metaKey && !e.ctrlKey;
		// What is not all on screen is never allowed by a key: it takes the button that says so.
		if (card?.unseen() && (enter || (plain && (e.key === "1" || e.key === "2")))) {
			e.preventDefault();
			e.stopPropagation();
		} else if (enter || (plain && e.key === "1")) allow();
		else if (plain && e.key === "2" && head.always && !isPlan) allow(true);
		else if (plain && e.key === "3") {
			if (isPlan) back();
			else void deny().catch(() => {});
		} else return;
		e.preventDefault();
		e.stopPropagation();
	}
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div
	bind:this={root}
	class="dock-card"
	role="region"
	aria-label={m.chat_decision_region()}
	aria-live="polite"
>
	{#if head}
		{#if decisions.asks.length > 1 || decisions.next}
			<div class="bar">
				{#if decisions.asks.length > 1}<span
						>{m.chat_decision_position({ at: 1, total: decisions.asks.length })}</span
					>{/if}
				{#if decisions.next}
					<Button size="sm" variant="ghost" tone="neutral" onclick={decisions.next}
						>{m.chat_decision_next_waiting()}<kbd>{shortcutFor("atlas::NextWaitingChat")}</kbd></Button
					>
				{/if}
			</div>
		{/if}
		{#key head.id}
			{#if item}
				<ApprovalCard
					bind:this={card}
					{item}
					subject={found?.call?.summary}
					held={{ ...head, input: head.input ?? found?.call?.input }}
					cwd={decisions.cwd}
					place={decisions.place}
					engine={decisions.engine}
					onallow={head.locked ? undefined : () => allow()}
					onalways={head.always && !head.locked ? () => allow(true) : undefined}
					ondeny={head.locked ? undefined : () => void deny().catch(() => {})}
					onchanges={head.locked ? undefined : back}
					extra={decisions.extra ? more : undefined}
					trailing={decisions.trailing ? end : undefined}
					onopenfile={decisions.openFile}
				/>
			{:else if at}
				<div class="form">
					{#if form}
						<div class="bar">
							<span>{m.chat_decision_position({ at: step + 1, total: questions.length })}</span>
							{#if at.header}<b>{at.header}</b>{/if}
						</div>
					{/if}
					{#key step}
						<QuestionCard
							ask={{
								question: at.question,
								multi: at.multi === true,
								options: (at.options ?? []).map((o) => ({
									key: o.label,
									title: o.label,
									...(o.description ? { detail: o.description } : {}),
								})),
							}}
							boxed={{ takes }}
							initial={picked[at.id]}
							onpick={head.locked ? undefined : (k) => choose([k])}
							onpickmany={head.locked ? undefined : choose}
							actions={head.locked || head.error ? why : undefined}
						/>
					{/key}
				</div>
			{:else if form}
				<section class="review" aria-label={m.chat_decision_review()}>
					<h3>{m.chat_decision_review()}</h3>
					<dl>
						{#each questions as q (q.id)}
							<dt>{q.question}</dt>
							<dd>{picked[q.id]?.join(", ")}</dd>
						{/each}
					</dl>
					<Button size="sm" onclick={() => void reply().catch(() => {})}
						>{m.chat_decision_send_answers()}<kbd>{kbd("cmd-enter")}</kbd></Button
					>
				</section>
			{/if}
			{#if head.kind === "question" && !head.locked && (decisions.dismiss || (form && step > 0))}
				<div class="bar">
					{#if form && step > 0}
						<Button size="sm" variant="ghost" tone="neutral" onclick={() => step--}
							>{m.common_action_back()}<kbd>{kbd("left")}</kbd></Button
						>
					{/if}
					{#if decisions.dismiss}
						<Button size="sm" variant="ghost" tone="neutral" onclick={dismiss}
							>{m.chat_decision_skip()}</Button
						>
					{/if}
				</div>
			{/if}
		{/key}
	{/if}
</div>

{#snippet more()}{@render decisions.extra!(head!.id)}{/snippet}
{#snippet end()}{@render decisions.trailing!(head!.id)}{/snippet}
{#snippet why()}
	{#if head?.locked}<p role="note">{head.locked}</p>{/if}
	{#if head?.error}<p role="alert">{head.error}</p>{/if}
{/snippet}

<style>
	.dock-card,
	.form {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	/* In a low pane the card gives way, not the message box under it. */
	.dock-card {
		flex: 0 1 auto;
		min-height: 120px;
		max-height: 60vh;
		overflow-y: auto;
	}
	.bar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.review {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		padding: 14px 16px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 30%, transparent);
		border-radius: 18px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 7%, var(--ca-surface-raised));
		overflow-wrap: anywhere;
	}
	h3 {
		margin: 0;
		font-size: 15px;
	}
	dl {
		margin: 0;
		font-size: 13px;
	}
	dt {
		color: var(--ca-text-secondary);
	}
	dd {
		margin: 0 0 6px;
	}
	kbd {
		margin-left: 6px;
		font-family: var(--mono);
		font-size: 11px;
		opacity: 0.7;
	}
</style>
