<!--
	A question beside the turn (`/btw`), over the message box: the work goes on and the conversation never sees it. One
	exchange at a time, the earlier ones a step back. Closed, a line says when an answer came.
-->
<script lang="ts">
	import {
		ArrowUp,
		ChevronLeft,
		ChevronRight,
		CornerDownLeft,
		MessageCircleQuestionMark,
		Plus,
		X,
	} from "@lucide/svelte";
	import { Button, Spinner } from "@codeatlasdev/ui";
	import { tick } from "svelte";
	import { SvelteSet } from "svelte/reactivity";
	import MessageText from "#lib/chat/MessageText.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { exchanges, unfinished, type Aside } from "./aside.ts";

	let {
		asides,
		engine,
		onask,
		onstop,
		onbring,
		onclose,
	}: {
		asides: readonly Aside[];
		/** Who answers, by name. */
		engine: string;
		/** `after`: the question it goes on with. Answers it as hostd keeps it. */
		onask: (id: string, question: string, after?: string) => Promise<Aside>;
		onstop: (id: string) => void;
		/** An answer goes to the message box, for the conversation to read. */
		onbring: (words: string) => void;
		/** The keys go back to the message box. */
		onclose: () => void;
	} = $props();

	let open = $state(false);
	/** The exchange on screen; none: a new one is being written. */
	let topic = $state<string>();
	let words = $state("");
	let field = $state<HTMLTextAreaElement>();
	let body = $state<HTMLElement>();

	const all = $derived(exchanges(asides));
	const at = $derived(all.findIndex((x) => x[0]!.topic === topic));
	const shown = $derived(all[at] ?? []);
	const last = $derived(shown.at(-1));

	/** Asked or answered while this was on screen, and not seen since. */
	const owed = new SvelteSet<string>();
	$effect(() => {
		for (const a of asides) if (unfinished(a)) owed.add(a.id);
	});
	$effect(() => {
		if (open) for (const a of shown) if (!unfinished(a)) owed.delete(a.id);
	});
	const news = $derived(open ? undefined : asides.findLast((a) => owed.has(a.id) && a.state !== "stopped"));

	// The words being written stay in sight.
	$effect(() => {
		void [last?.answer, last?.state];
		if (last && body) body.scrollTop = body.scrollHeight;
	});

	/** `/btw`: with words they are asked now; without, the field waits for them. */
	export function ask(question: string) {
		open = true;
		topic = undefined;
		if (question.trim()) put(question.trim());
		else write();
	}

	/** Escape in the message box: this closes before anything is stopped. */
	export function escape(): boolean {
		const was = open;
		open = false;
		return was;
	}

	function put(question: string, after?: Aside) {
		const id = crypto.randomUUID();
		const mine = after?.topic ?? id;
		topic = mine;
		void onask(id, question, after?.id).then((kept) => {
			if (topic === mine) topic = kept.topic;
		});
	}

	function send() {
		const question = words.trim();
		if (!question) return;
		words = "";
		put(question, last);
	}

	function write() {
		words = "";
		void tick().then(() => field?.focus());
	}

	function close() {
		open = false;
		onclose();
	}

	function keydown(e: KeyboardEvent) {
		if (e.isComposing || e.keyCode === 229) return;
		if (e.key !== "Escape") return;
		e.preventDefault();
		e.stopPropagation();
		close();
	}
</script>

{#if news}
	<button
		type="button"
		class="news"
		onclick={() => {
			topic = news.topic;
			open = true;
		}}
	>
		{#if unfinished(news)}<Spinner size={12} />{:else}<MessageCircleQuestionMark
				size={13}
				aria-hidden="true"
			/>{/if}
		<span
			>{unfinished(news)
				? m.chat_aside_asking({ question: news.question })
				: m.chat_aside_ready({ question: news.question })}</span
		>
	</button>
{:else if open}
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<section class="sheet" class:full={shown.length > 0} aria-label={m.chat_aside_title()} onkeydown={keydown}>
		<header>
			<span class="mark" aria-hidden="true"><MessageCircleQuestionMark size={15} /></span>
			<h3>{m.chat_aside_title()}</h3>
			<span class="note">{m.chat_aside_note()}</span>
			{#if all.length > 1 || (all.length && at < 0)}
				<button
					type="button"
					class="icon"
					aria-label={m.chat_aside_earlier()}
					title={m.chat_aside_earlier()}
					disabled={at === 0}
					onclick={() => (topic = all.at(at < 0 ? -1 : at - 1)![0]!.topic)}><ChevronLeft size={15} /></button
				>
				<button
					type="button"
					class="icon"
					aria-label={m.chat_aside_later()}
					title={m.chat_aside_later()}
					disabled={at < 0 || at === all.length - 1}
					onclick={() => (topic = all[at + 1]![0]!.topic)}><ChevronRight size={15} /></button
				>
			{/if}
			{#if at >= 0}
				<button
					type="button"
					class="icon"
					aria-label={m.chat_aside_new()}
					title={m.chat_aside_new()}
					onclick={() => {
						topic = undefined;
						write();
					}}><Plus size={15} /></button
				>
			{/if}
			<button
				type="button"
				class="icon"
				aria-label={m.common_action_close()}
				title={m.common_action_close()}
				onclick={close}><X size={15} /></button
			>
		</header>
		{#if shown.length}
			<div class="body" bind:this={body} aria-live="polite" aria-busy={!!last && unfinished(last)}>
				{#each shown as a (a.id)}
					<p class="question ca-selectable">{a.question}</p>
					{#if a.answer}<MessageText text={a.answer} streaming={a.state === "running"} />{/if}
					{#if unfinished(a)}
						<div class="state">
							<Spinner size={12} />
							<span>{a.state === "waiting" ? m.chat_aside_waits() : m.chat_aside_answers({ engine })}</span>
							<Button size="sm" variant="ghost" onclick={() => onstop(a.id)}>{m.chat_stop()}</Button>
						</div>
					{:else if a.state === "done"}
						<div class="state">
							<Button
								size="sm"
								variant="ghost"
								onclick={() => {
									open = false;
									onbring(m.chat_aside_words({ question: a.question, answer: a.answer }));
								}}
							>
								{#snippet leading()}<CornerDownLeft size={13} />{/snippet}
								{m.chat_aside_bring()}
							</Button>
						</div>
					{:else}
						<div class="state">
							<span class:failed={a.state === "failed"}
								>{a.state === "stopped" ? m.chat_aside_stopped() : (a.why ?? m.chat_aside_failed())}</span
							>
							{#if a === last}
								<Button size="sm" variant="ghost" onclick={() => put(a.question, a)}
									>{m.common_action_retry()}</Button
								>
							{/if}
						</div>
					{/if}
				{/each}
			</div>
		{/if}
		<div class="atlas-field ask">
			<textarea
				bind:this={field}
				bind:value={words}
				rows="1"
				placeholder={shown.length ? m.chat_aside_more() : m.chat_aside_first({ engine })}
				aria-label={shown.length ? m.chat_aside_more() : m.chat_aside_first({ engine })}
				onkeydown={(e) => {
					if (e.key !== "Enter" || e.shiftKey || e.isComposing || e.keyCode === 229) return;
					e.preventDefault();
					send();
				}}></textarea>
			<button
				type="button"
				class="icon send"
				aria-label={m.chat_aside_send()}
				title={m.chat_aside_send()}
				aria-disabled={!words.trim()}
				onclick={send}><ArrowUp size={14} /></button
			>
		</div>
	</section>
{/if}

<style>
	.news {
		display: flex;
		align-items: center;
		gap: 8px;
		align-self: start;
		min-width: 0;
		max-width: min(420px, 100%);
		padding: 5px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		background: var(--ca-surface-raised);
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.news:hover {
		border-color: var(--chat-accent, var(--ca-brand-main));
	}
	.news > :global(svg),
	.mark {
		flex: none;
		color: var(--chat-accent, var(--ca-brand-main));
	}
	.news span {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.sheet {
		display: flex;
		flex: none;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
		padding: 10px 12px 12px;
		box-sizing: border-box;
		border: 1px solid
			color-mix(in oklab, var(--chat-accent, var(--ca-brand-main)) 34%, var(--ca-outline-subtle));
		border-radius: 14px;
		background: var(--ca-surface-raised);
	}
	/* One height from the question to the last word of the answer: nothing moves while it is written. */
	.sheet.full {
		flex: 0 1 320px;
		min-height: 140px;
	}
	header {
		display: flex;
		flex: none;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}
	.mark {
		display: grid;
	}
	h3 {
		flex: none;
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.note {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		font-size: 12px;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	.icon {
		display: grid;
		flex: none;
		place-items: center;
		width: 26px;
		height: 26px;
		padding: 0;
		border: 0;
		border-radius: 8px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.icon:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.icon:disabled {
		opacity: 0.4;
	}
	.body {
		display: flex;
		flex: 1;
		flex-direction: column;
		gap: 6px;
		min-height: 0;
		overflow: auto;
		overscroll-behavior: contain;
		scrollbar-gutter: stable;
	}
	.question {
		margin: 0;
		font-size: 13.5px;
		font-weight: 600;
		line-height: 1.5;
		overflow-wrap: anywhere;
		white-space: pre-wrap;
		color: var(--ca-text-primary);
	}
	.state + .question {
		margin-top: 8px;
	}
	.state {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.state span {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.state .failed {
		color: var(--ca-semantic-error);
	}
	.ask {
		display: flex;
		flex: none;
		align-items: end;
		gap: 4px;
		padding: 4px 4px 4px 10px;
	}
	textarea {
		flex: 1;
		min-width: 0;
		max-height: 96px;
		padding: 4px 0;
		border: 0;
		outline: none;
		resize: none;
		field-sizing: content;
		background: none;
		font: inherit;
		font-size: 13.5px;
		line-height: 1.4;
		color: var(--ca-text-primary);
	}
	.send {
		border-radius: 50%;
		background: var(--chat-accent, var(--ca-brand-main));
		color: var(--ca-surface-base);
	}
	.send:hover:not([aria-disabled="true"]) {
		background: var(--chat-accent, var(--ca-brand-main));
		color: var(--ca-surface-base);
	}
	.send[aria-disabled="true"] {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
</style>
