<script lang="ts">
	/**
	 * TaskReply — the body of a finished task: the automation note, then either the summary with "See full reply" or
	 * the reply (a long one split into chat messages). Whatever is shown folds by its rendered height behind "Show
	 * more" (`Foldable`). The text is the agent's: rendered as untrusted (`renderReply`). Fold / full flags live in
	 * ChatState.expandedResults.
	 */
	import { Check } from "@lucide/svelte";
	import type { CrewmateTask } from "#lib/crew.ts";
	import { renderReply } from "#lib/viewers/markdown.ts";
	import { msgIn } from "#lib/crew/motion.ts";
	import { replyParts } from "#lib/crew/replyParts.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import Foldable from "./Foldable.svelte";
	import { expandKey } from "./taskView.ts";
	import { m } from "#lib/i18n/m.ts";

	let { task: t, chat }: { task: CrewmateTask; chat: ChatState } = $props();

	const raw = $derived(t.result ?? m.crew_chat_task_reply_done());
	const shownFull = $derived(chat.expandedResults.has(expandKey.full(t.id)));
	const foldKey = $derived(expandKey.reply(t.id));
</script>

{#if t.action?.kind === "add_trigger" && t.answer}
	<div class="task-note">
		{#if t.answer === "add"}
			<Check size={12} aria-hidden="true" /> {m.crew_chat_task_reply_automation_added()}
		{:else}
			{m.crew_chat_task_reply_not_added()}
		{/if}
	</div>
{/if}
<Foldable open={chat.expandedResults.has(foldKey)} ontoggle={(on) => chat.setExpanded(foldKey, on)}>
	{#if t.summarized}
		<div class="md-result ca-selectable">{@html renderReply(shownFull ? (t.reply_full ?? raw) : raw)}</div>
	{:else}
		{@const parts = replyParts(raw)}
		{#if parts.length > 1}
			<!-- A long reply as a few chat messages, one per section, instead of one long document. -->
			{#each parts as part, pi (pi)}
				<div class="md-result ca-selectable reply-part" in:msgIn={{ delay: pi * 90 }}>
					{@html renderReply(part)}
				</div>
			{/each}
		{:else}
			<div class="md-result ca-selectable">{@html renderReply(raw)}</div>
		{/if}
	{/if}
</Foldable>
{#if t.summarized}
	<button class="show-more" onclick={() => chat.setExpanded(expandKey.full(t.id), !shownFull)}>
		{shownFull ? m.crew_chat_task_reply_show_summary() : m.crew_chat_task_reply_see_full_reply()}
	</button>
{/if}

<style>
	/* Consecutive messages of one reply sit close together, like a burst of chat messages. */
	.reply-part + .reply-part {
		margin-top: 6px;
	}
	.show-more {
		font-size: 11.5px;
		color: var(--ca-brand-main);
		background: none;
		border: none;
		padding: 2px 0;
		cursor: default;
		margin-top: 2px;
	}
</style>
