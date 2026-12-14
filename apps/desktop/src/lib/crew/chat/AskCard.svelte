<script lang="ts">
	/**
	 * AskCard — the card a crewmate asks a choice with: the question, lettered options and "Other…" for a typed answer.
	 * Two uses. The reply of a settled task that is an ask (a dismiss button, "Other…" always, whatever `allow_text` says;
	 * picking or typing calls `onanswer` with the option's title or the text). A question the crewmate is blocked on
	 * (`task.ask`): no dismiss, "Other…" only when the caller says so (`freeText`, from `allow_text`), and an option calls `onpick` with its key, which
	 * is what hostd's `crewmate_answer` takes; `disabled` while the answer is on its way.
	 */
	import type { AskPayload } from "./parseAsk.ts";
	import { m } from "#lib/i18n/m.ts";
	import ChoiceOther from "./ChoiceOther.svelte";

	interface Props {
		ask: AskPayload;
		onanswer: (text: string) => void;
		/** The answer is an option's key (a question the crewmate is blocked on), not its title. */
		onpick?: (key: string) => void;
		ondismiss?: () => void;
		disabled?: boolean;
		/** Whether "Other…" is offered. */
		freeText?: boolean;
	}

	let { ask, onanswer, onpick, ondismiss, disabled = false, freeText = true }: Props = $props();
</script>

<div class="ask-card">
	<div class="ask-question">
		<span>{ask.question}</span>
		{#if ondismiss}
			<button class="ask-dismiss" aria-label={m.crew_chat_ask_card_dismiss()} onclick={ondismiss}>×</button>
		{/if}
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
		<ChoiceOther letter={String.fromCharCode(65 + ask.options.length)} {disabled} onsubmit={onanswer} />
	{/if}
</div>

<style>
	.ask-question {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 14px 18px 12px;
		font-size: 15px;
		font-weight: 500;
		color: var(--ca-text-primary);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.ask-dismiss {
		background: none;
		border: none;
		color: var(--ca-text-secondary);
		cursor: default;
		font-size: 16px;
		line-height: 1;
		padding: 0 2px;
		flex: none;
	}
	.ask-dismiss:hover {
		color: var(--ca-text-primary);
	}
</style>
