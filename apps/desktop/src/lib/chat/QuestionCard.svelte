<!-- A question of the agent: numbers answer it (T10). Once answered it is one line. -->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { untrack } from "svelte";
	import { SvelteSet } from "svelte/reactivity";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import Card from "./Card.svelte";
	import { ownsKey } from "./ownKey.ts";
	import Receipt from "./Receipt.svelte";
	import { answererName } from "./words.ts";
	import type { Question } from "./view.ts";

	let {
		ask,
		open = true,
		onpick,
		onpickmany,
		cut = false,
		unanswered = false,
		actions,
		boxed,
		initial,
		letters = false,
		lead,
		more,
	}: {
		ask: Question;
		open?: boolean;
		/** Never answered: the turn was cut. */
		cut?: boolean | undefined;
		/** The person stopped the turn at it. */
		unanswered?: boolean | undefined;
		onpick?: ((key: string) => void) | undefined;
		/** For a question that takes several options. */
		onpickmany?: ((keys: string[]) => void) | undefined;
		actions?: Snippet | undefined;
		/** Docked above the box: its keys also count in the empty box, as `takes` says; free words are written there, and the box says so. */
		boxed?: { takes: (e: KeyboardEvent) => boolean } | undefined;
		/** What was chosen before, when the person goes back to it. */
		initial?: string[] | undefined;
		/** Options are A, B, C and answered by those keys too. */
		letters?: boolean | undefined;
		/** Over the options: what narrows them down. */
		lead?: Snippet | undefined;
		/** One more row after the options, given its key: a button with `kbd` and words, as the others. */
		more?: Snippet<[string]> | undefined;
	} = $props();
	let last = $state<HTMLLIElement>();
	const keyOf = (i: number) => (letters ? String.fromCharCode(65 + i) : i + 1);

	const several = $derived(ask.multi === true && onpickmany !== undefined);
	const chosen = new SvelteSet<string>();
	// Another question starts with nothing chosen.
	$effect(() => {
		void ask.question;
		chosen.clear();
		for (const k of untrack(() => initial) ?? []) chosen.add(k);
	});
	const choose = (key: string) => {
		if (!several) return onpick?.(key);
		if (!chosen.delete(key)) chosen.add(key);
	};
	let here = $state<HTMLSpanElement>();
	/** Whether a digit pressed now answers: the focus is in this conversation and not in a field of it. */
	let presses = $state(false);
	function look() {
		const on = document.activeElement;
		presses =
			!!on?.closest("[data-chat]")?.contains(here!) && !on.closest("input, textarea, [contenteditable]");
	}
	$effect(look);

	function onkeydown(e: KeyboardEvent) {
		// Taken already: another question of this conversation answers one press.
		if (e.defaultPrevented) return;
		if (ask.answer || !open || !onpick || e.altKey || e.repeat) return;
		if (boxed) {
			if (!boxed.takes(e)) return;
			if (several && chosen.size && e.key === "Enter" && primaryKey(e) && !e.shiftKey) {
				e.preventDefault();
				return onpickmany!([...chosen]);
			}
		} else {
			// A digit typed into a field is text.
			if (
				!ownsKey(e, here) ||
				(e.target as HTMLElement | null)?.closest("input, textarea, [contenteditable]")
			)
				return;
		}
		if (e.metaKey || e.ctrlKey) return;
		const letter = letters && /^[a-z]$/i.test(e.key) ? e.key.toUpperCase().charCodeAt(0) - 65 : undefined;
		const index = letter ?? Number(e.key) - 1;
		if (more && index === ask.options.length) {
			e.preventDefault();
			return last?.querySelector("button")?.click();
		}
		const option = ask.options[index];
		if (!option) return;
		e.preventDefault();
		choose(option.key);
	}
</script>

<!-- Before the box handles the key: what it sends replaces this card's question. -->
<svelte:window onkeydowncapture={onkeydown} />
<svelte:document onfocusin={look} onfocusout={() => queueMicrotask(look)} />
<span bind:this={here} hidden></span>

{#if ask.answer}
	<div class="done">
		<div class="q">{ask.question}</div>
		{#each ask.answer.each ?? [] as one, i (i)}
			<div class="q">{one.question}: {one.text}</div>
		{/each}
		<Receipt
			tone="yes"
			text={m.chat_answered({ answer: ask.answer.text })}
			who={answererName(ask.answer.by)}
			at={ask.answer.at}
		/>
	</div>
{:else if open}
	<Card title={ask.question} calm>
		{@render lead?.()}
		{#if ask.options.length || more}
			<ol>
				{#each ask.options as option, i (i)}
					<li>
						<button
							type="button"
							disabled={!onpick}
							aria-pressed={several ? chosen.has(option.key) : undefined}
							onclick={() => choose(option.key)}
						>
							<kbd aria-hidden="true">{keyOf(i)}</kbd>
							<span
								><b>{option.title}</b>{#if option.detail}<small>{option.detail}</small>{/if}</span
							>
						</button>
					</li>
				{/each}
				{#if more}<li bind:this={last}>{@render more(String(keyOf(ask.options.length)))}</li>{/if}
			</ol>
			{#if onpick && !boxed && !letters}
				<p>{presses ? m.chat_question_hint() : m.chat_question_write()}</p>
			{/if}
			{#if several}
				<div class="send">
					<Button size="sm" disabled={!chosen.size} onclick={() => onpickmany!([...chosen])}
						>{m.chat_send()}{#if boxed}<kbd>{kbd("cmd-enter")}</kbd>{/if}</Button
					>
				</div>
			{/if}
		{/if}
		{@render actions?.()}
	</Card>
{:else}
	<div class="done">
		<div class="q">{ask.question}</div>
		{#if cut}<Receipt tone="late" text={m.chat_receipt_question_cut()} />
		{:else if unanswered}<Receipt tone="late" text={m.chat_receipt_question_stopped()} />{/if}
	</div>
{/if}

<style>
	ol {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	ol :global(li > button) {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-height: 34px;
		padding: 5px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		background: var(--ca-surface-base);
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	ol :global(li > button[aria-pressed="true"]) {
		border-color: var(--chat-accent, var(--ca-brand-main));
		background: var(--ca-vibrancy-fill);
	}
	ol :global(li > button:hover:not(:disabled)) {
		background: var(--ca-vibrancy-fill);
	}
	/* Name, then what it is on the same line; under it only where they do not fit. */
	ol :global(li > button > span) {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 0 8px;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	ol :global(b) {
		font-weight: 500;
	}
	small {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	ol :global(kbd) {
		flex: none;
		display: grid;
		place-items: center;
		width: 20px;
		height: 20px;
		border-radius: 5px;
		background: var(--ca-vibrancy-fill);
		font-family: var(--mono);
		font-size: 11.5px;
	}
	.send kbd {
		margin-left: 6px;
		font-family: var(--mono);
		font-size: 11px;
		opacity: 0.7;
	}
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.q {
		font-size: 13px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
</style>
