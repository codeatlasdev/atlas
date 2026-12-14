<script lang="ts">
	/**
	 * TaskReply — the body of a finished task: the automation note, then either the ask card, the summary with
	 * "See full reply", a long reply split into chat messages, or one reply that folds past a dozen lines; and the
	 * usage footer. Fold / full / dismissed flags live in ChatState.expandedResults.
	 */
	import { ChevronDown, ChevronUp, Check } from "@lucide/svelte";
	import type { CrewmateTask } from "#lib/crew.ts";
	import { renderMarkdown } from "#lib/viewers/markdown.ts";
	import { msgIn } from "#lib/crew/motion.ts";
	import { replyParts } from "#lib/crew/replyParts.ts";
	import AskCard from "./AskCard.svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import { parseAsk } from "./parseAsk.ts";
	import { collapsedText, expandKey, shouldCollapse } from "./taskView.ts";
	import { m } from "#lib/i18n/m.ts";

	let { task: t, chat }: { task: CrewmateTask; chat: ChatState } = $props();

	const html = (text: string) => renderMarkdown(text, "", false);

	const raw = $derived(t.result ?? m.crew_chat_task_reply_done());
	const ask = $derived(parseAsk(t.result));
	const dismissed = $derived(chat.isDismissed(t.id));
	const folded = $derived(shouldCollapse(raw) && !chat.expandedResults.has(t.id));
	const shownFull = $derived(chat.expandedResults.has(expandKey.full(t.id)));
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
{#if ask && !dismissed}
	<AskCard
		{ask}
		onanswer={(text) => void chat.sendText(text)}
		ondismiss={() => chat.setExpanded(expandKey.dismissed(t.id), true)}
	/>
{:else if !ask && !dismissed}
	{#if t.summarized && !shownFull}
		<div class="md-result ca-selectable">{@html html(raw)}</div>
		<button class="show-more" onclick={() => chat.setExpanded(expandKey.full(t.id), true)}>
			{m.crew_chat_task_reply_see_full_reply()}
		</button>
	{:else if t.summarized && shownFull}
		<div class="md-result ca-selectable">{@html html(t.reply_full ?? raw)}</div>
		<button class="show-more" onclick={() => chat.setExpanded(expandKey.full(t.id), false)}>
			{m.crew_chat_task_reply_show_summary()}
		</button>
	{:else}
		{@const parts = replyParts(raw)}
		{#if parts.length > 1}
			<!-- A long reply as a few chat messages, one per section, instead of one long document. -->
			{#each parts as part, pi (pi)}
				<div class="md-result ca-selectable reply-part" in:msgIn={{ delay: pi * 90 }}>{@html html(part)}</div>
			{/each}
		{:else}
			<div class="md-result ca-selectable" class:collapsed={folded}>
				{@html html(folded ? collapsedText(raw) : raw)}
			</div>
			{#if shouldCollapse(raw)}
				<button class="show-more" onclick={() => chat.setExpanded(t.id, folded)}>
					{folded ? m.crew_chat_task_reply_show_more() : m.crew_chat_task_reply_show_less()}
					{#if folded}<ChevronDown size={12} aria-hidden="true" />{:else}<ChevronUp
							size={12}
							aria-hidden="true"
						/>{/if}
				</button>
			{/if}
		{/if}
	{/if}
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
