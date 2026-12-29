<!-- The one row under a finished answer: copy it, and in its menu the markdown source or the whole conversation. -->
<script lang="ts">
	import { onDestroy } from "svelte";
	import { Check, Copy, Ellipsis } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { label } from "#lib/keys.ts";
	import { answerCopy, conversationMarkdown, writeClipboard, type Copied } from "./copy.ts";
	import type { TurnData } from "./rows.ts";

	/** `last`: the answer the keyboard copies, so its button says the key. */
	let { text, turns, last = false }: { text: string; turns: readonly TurnData[]; last?: boolean } = $props();

	let copied = $state(false);
	let back: ReturnType<typeof setTimeout> | undefined;
	onDestroy(() => clearTimeout(back));

	function copy(what: Copied) {
		writeClipboard(what).then(
			() => {
				copied = true;
				clearTimeout(back);
				back = setTimeout(() => (copied = false), 1500);
			},
			(err) => toast.error(errText(err)),
		);
	}
</script>

<div class="actions" data-answer>
	<button
		type="button"
		class="copy"
		title={last ? label("alt-cmd-c") : undefined}
		onclick={() => copy(answerCopy(text))}
	>
		{#if copied}<Check size={13} aria-hidden="true" />{:else}<Copy size={13} aria-hidden="true" />{/if}
		<span>{copied ? m.chat_answer_copied() : m.common_action_copy()}</span>
	</button>
	<DropdownMenu align="start">
		{#snippet triggerChild(props)}
			<button
				{...props}
				type="button"
				aria-label={m.chat_answer_copy_more()}
				title={m.chat_answer_copy_more()}
			>
				<Ellipsis size={14} aria-hidden="true" />
			</button>
		{/snippet}
		<DropdownMenuItem onclick={() => copy({ plain: text })}>{m.chat_answer_copy_markdown()}</DropdownMenuItem>
		<DropdownMenuItem onclick={() => copy(answerCopy(conversationMarkdown(turns)))}>
			{m.chat_answer_copy_conversation()}
		</DropdownMenuItem>
	</DropdownMenu>
</div>

<style>
	.actions {
		display: flex;
		align-items: center;
		gap: 2px;
		margin: 4px 0 0 -6px;
	}
	button {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		height: 24px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	button:is(:hover, :focus-visible) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
