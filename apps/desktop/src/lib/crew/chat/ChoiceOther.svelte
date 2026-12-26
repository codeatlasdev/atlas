<script lang="ts">
	/**
	 * ChoiceOther — the last option of every conversational choice card, added by the client (never by the agent):
	 * "Other…" opens a field for the owner's own answer. Picking it sends nothing; the text goes out on Send or Enter,
	 * only when it has something in it, and Escape closes the field and returns to the options. Rendered right after
	 * the card's own options so it takes the next letter and the same look.
	 */
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { tick } from "svelte";

	interface Props {
		/** The badge of this option: the letter after the agent's last one. */
		letter: string;
		disabled?: boolean;
		onsubmit: (text: string) => void;
		/** What is typed while the field is open, `undefined` while it is closed; the caller keeps it (bind). */
		draft?: string;
	}

	let { letter, disabled = false, onsubmit, draft = $bindable() }: Props = $props();

	const open = $derived(draft !== undefined);
	let toggle: HTMLButtonElement | undefined = $state();
	let input: HTMLInputElement | undefined = $state();

	const answer = $derived(draft?.trim() ?? "");

	async function show() {
		draft = open ? undefined : "";
		// Only on the press: a field that was left open does not take the focus when the screen comes back.
		await tick();
		input?.focus();
	}
	function submit() {
		if (answer && !disabled) onsubmit(answer);
	}
	function onkeydown(e: KeyboardEvent) {
		if (e.key === "Enter") {
			e.preventDefault();
			submit();
		} else if (e.key === "Escape") {
			// Only the field: Escape must not also close the dialog or panel the card sits in.
			e.stopPropagation();
			draft = undefined;
			toggle?.focus();
		}
	}
</script>

<button class="ask-option" aria-expanded={open} {disabled} bind:this={toggle} onclick={show}>
	<span class="ask-key">{letter}</span>
	<div class="ask-opt-body">
		<span class="ask-opt-title">{m.crew_chat_choice_other()}</span>
	</div>
</button>
{#if open}
	<div class="other-field">
		<input
			bind:this={input}
			bind:value={() => draft ?? "", (v) => (draft = v)}
			class="other-input"
			type="text"
			placeholder={m.crew_chat_ask_card_type_your_own_answer()}
			aria-label={m.crew_chat_ask_card_type_your_own_answer()}
			{onkeydown}
		/>
		<Button size="sm" disabled={!answer || disabled} onclick={submit}>
			{m.crew_chat_action_text_answer_submit()}
		</Button>
	</div>
{/if}

<style>
	.other-field {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 18px 12px;
	}
	.other-input {
		flex: 1;
		min-width: 0;
		background: var(--ca-surface-base);
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		padding: 6px 10px;
		font-size: 13px;
		color: var(--ca-text-primary);
		outline: none;
		box-sizing: border-box;
	}
	.other-input:focus {
		border-color: var(--ca-brand-main);
	}
</style>
