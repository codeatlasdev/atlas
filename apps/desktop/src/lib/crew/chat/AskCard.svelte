<script lang="ts">
	/**
	 * AskCard — the card a crewmate answers a task with when it needs a choice: the question with a dismiss
	 * button, lettered options and, always, "Other…" for a typed answer (whatever `allow_text` says). Picking or
	 * typing calls `onanswer`.
	 */
	import type { AskPayload } from "./parseAsk.ts";
	import { m } from "#lib/i18n/m.ts";
	import ChoiceOther from "./ChoiceOther.svelte";

	interface Props {
		ask: AskPayload;
		onanswer: (text: string) => void;
		ondismiss: () => void;
	}

	let { ask, onanswer, ondismiss }: Props = $props();
</script>

<div class="ask-card">
	<div class="ask-question">
		<span>{ask.question}</span>
		<button class="ask-dismiss" aria-label={m.crew_chat_ask_card_dismiss()} onclick={ondismiss}>×</button>
	</div>
	{#each ask.options as opt, oi (opt.key)}
		<button class="ask-option" onclick={() => onanswer(opt.title)}>
			<span class="ask-key">{String.fromCharCode(65 + oi)}</span>
			<div class="ask-opt-body">
				<span class="ask-opt-title">{opt.title}</span>
				{#if opt.subtitle}<span class="ask-opt-sub">{opt.subtitle}</span>{/if}
			</div>
		</button>
	{/each}
	<ChoiceOther letter={String.fromCharCode(65 + ask.options.length)} onsubmit={onanswer} />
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
