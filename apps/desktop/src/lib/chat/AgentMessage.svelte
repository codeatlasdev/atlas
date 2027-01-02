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
	import Card from "#lib/mail/Card.svelte";
	import Party from "#lib/mail/Party.svelte";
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

<Card
	label={`${kind}: ${from.name}`}
	waits={state === "waiting" || state === "delivered" || state === "read" || (from.ask && !state)}
	{text}
	{open}
	{ontoggle}
>
	{#snippet head()}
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
			<span class="chip success">{m.mail_state_answered()}</span>
		{:else if state === "waiting" || state === "delivered" || state === "read"}
			<span class="chip warning">{m.chat_from_unanswered()}</span>
		{/if}
		{#if at}<time>{sinceWords(at, clock.now)}</time>{/if}
	{/snippet}
	{#snippet under()}
		{#if asked}
			<p class="asked" title={asked}>
				<CornerDownRight size={12} aria-hidden="true" /><span
					>{m.chat_from_answering({ question: asked })}</span
				>
			</p>
		{/if}
	{/snippet}
</Card>

<style>
	.who {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 0 4px;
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
</style>
