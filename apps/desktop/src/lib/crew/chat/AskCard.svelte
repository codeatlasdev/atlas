<script lang="ts">
	/**
	 * AskCard — the card of a question the crewmate is blocked on (`task.ask`, hostd's `ask_user`): the question, lettered
	 * options and "Other…" for a typed answer, only when the caller says so (`freeText`, from `allow_text`). An option calls
	 * `onpick` with its key, which is what hostd's `crewmate_answer` takes; typing calls `onanswer`; `disabled` while the
	 * answer is on its way.
	 */
	import type { AskCard as Ask } from "#lib/crew.ts";
	import ChoiceOther from "./ChoiceOther.svelte";

	interface Props {
		ask: Ask;
		onanswer: (text: string) => void;
		/** The answer is an option's key, not its title; without it a pick calls `onanswer` with the title. */
		onpick?: (key: string) => void;
		disabled?: boolean;
		/** Whether "Other…" is offered. */
		freeText?: boolean;
		/** What is typed under "Other…" (bind): see `ChoiceOther`. */
		draft?: string;
	}

	let { ask, onanswer, onpick, disabled = false, freeText = true, draft = $bindable() }: Props = $props();
</script>

<div class="ask-card">
	<div class="ask-question">
		<span>{ask.question}</span>
	</div>
	{#each ask.options as opt, oi (opt.key)}
		<button class="ask-option" {disabled} onclick={() => (onpick ? onpick(opt.key) : onanswer(opt.title))}>
			<span class="ask-key">{String.fromCharCode(65 + oi)}</span>
			<div class="ask-opt-body">
				<span class="ask-opt-title">{opt.title}</span>
				{#if opt.subtitle}<span class="ask-opt-sub">{opt.subtitle}</span>{/if}
			</div>
		</button>
	{/each}
	{#if freeText}
		<ChoiceOther
			letter={String.fromCharCode(65 + ask.options.length)}
			{disabled}
			onsubmit={onanswer}
			bind:draft
		/>
	{/if}
</div>

<style>
	.ask-question {
		padding: 14px 18px 12px;
		font-size: 15px;
		font-weight: 500;
		color: var(--ca-text-primary);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
</style>
