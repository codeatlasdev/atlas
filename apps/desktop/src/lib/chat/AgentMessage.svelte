<!--
	Words another agent wrote to this one, never to be taken for the person's: its side, its engine and name (a press
	goes to it), what it is, and the words folded to a few lines.
-->
<script lang="ts">
	import { CornerDownRight } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import { sinceWords } from "#lib/computers/view.ts";
	import { m } from "#lib/i18n/m.ts";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import Party from "#lib/mail/Party.svelte";
	import MessageText from "./MessageText.svelte";
	import type { From } from "./wire.ts";

	let {
		from,
		text,
		at,
		open,
		ontoggle,
	}: {
		from: From;
		text: string;
		at?: number | undefined;
		open: boolean;
		ontoggle: () => void;
	} = $props();

	const clock = useNow(60_000);
	const brief = $derived(from.kind === "parent");
	const answer = $derived(from.reply_to !== undefined);
	const asked = $derived(from.reply_to ? mail.list.find((x) => x.id === from.reply_to)?.text : undefined);
	const state = $derived(from.ask ? mail.list.find((x) => x.id === from.mail)?.state : undefined);
	const long = $derived(text.length > 420 || text.split("\n").length > 6);
	const kind = $derived(
		brief
			? m.chat_from_brief()
			: answer
				? m.chat_from_answer()
				: from.ask
					? m.chat_from_question()
					: m.chat_from_message(),
	);
</script>

<article
	class="theirs"
	class:waits={state === "waiting" || state === "delivered" || state === "read" || (from.ask && !state)}
	aria-label={`${kind}: ${from.name}`}
>
	<header>
		{#if from.kind === "parent"}
			<!-- The one that started this helper: Back and the parent button lead to it. -->
			<span class="who"
				>{#if from.engine}<AgentLogo agent={from.engine} size={14} />{/if}<b>{from.name}</b></span
			>
		{:else}
			<Party name={from.name} />
		{/if}
		<span class="kind">{kind}</span>
		{#if state === "answered"}
			<span class="chip answered">{m.mail_state_answered()}</span>
		{:else if state === "waiting" || state === "delivered" || state === "read"}
			<span class="chip open">{m.chat_from_unanswered()}</span>
		{/if}
		{#if at}<time>{sinceWords(at, clock.now)}</time>{/if}
	</header>
	{#if asked}
		<p class="asked" title={asked}>
			<CornerDownRight size={12} aria-hidden="true" /><span>{m.chat_from_answering({ question: asked })}</span
			>
		</p>
	{/if}
	<div class="words ca-selectable" class:clipped={long && !open}>
		<MessageText {text} />
	</div>
	{#if long}
		<button type="button" class="more" aria-expanded={open} onclick={ontoggle}
			>{open ? m.chat_show_less() : m.chat_show_all()}</button
		>
	{/if}
</article>

<style>
	.theirs {
		display: flex;
		flex-direction: column;
		align-items: stretch;
		gap: 6px;
		box-sizing: border-box;
		width: min(100%, 620px);
		min-width: 0;
		padding: 9px 12px 10px;
		border: 1px solid var(--ca-outline-subtle);
		border-left: 3px solid var(--ca-outline-default);
		border-radius: 6px 14px 14px 6px;
		background: var(--ca-surface-raised);
		text-align: left;
	}
	.waits {
		border-left-color: var(--ca-semantic-warning);
	}
	header {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
		min-width: 0;
		font-size: 12.5px;
	}
	.who {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 0 4px;
	}
	.kind,
	time {
		color: var(--ca-text-secondary);
		font-size: 11.5px;
	}
	time {
		margin-left: auto;
		font-variant-numeric: tabular-nums;
	}
	.chip {
		padding: 1px 7px;
		border-radius: 99px;
		font-size: 11px;
		font-weight: 600;
	}
	.open {
		background: color-mix(in oklab, var(--ca-semantic-warning) 16%, transparent);
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.answered {
		background: color-mix(in oklab, var(--ca-semantic-success) 14%, transparent);
		color: color-mix(in oklab, var(--ca-semantic-success) 70%, var(--ca-text-primary));
	}
	.asked {
		display: flex;
		align-items: center;
		gap: 5px;
		margin: 0;
		padding: 0 4px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		min-width: 0;
	}
	.asked span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.words {
		min-width: 0;
		padding: 0 4px;
		font-size: 13.5px;
		overflow-wrap: anywhere;
	}
	.words.clipped {
		max-height: 112px;
		overflow: hidden;
		mask-image: linear-gradient(to bottom, black 65%, transparent);
	}
	.more {
		align-self: flex-start;
		padding: 0 4px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 11.5px;
		text-decoration: underline;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.more:hover {
		color: var(--ca-text-primary);
	}
</style>
