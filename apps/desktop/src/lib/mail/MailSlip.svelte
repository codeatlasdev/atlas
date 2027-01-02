<!--
	A message between agents, apart from what a person writes and what an agent answers: who, to whom, the text and its
	true state. An ask and its reply are one slip.
-->
<script lang="ts">
	import { useNow } from "#lib/clock.svelte.ts";
	import { sinceWords } from "#lib/computers/view.ts";
	import { m } from "#lib/i18n/m.ts";
	import { mail } from "./mail.svelte.ts";
	import { whenOnScreen } from "./onScreen.ts";
	import Card from "./Card.svelte";
	import Party from "./Party.svelte";
	import type { AgentMail } from "./types.ts";
	import { stateOf, type Pair } from "./view.ts";

	let { pair, here, heading }: { pair: Pair; here?: string | undefined; heading?: string | undefined } =
		$props();

	const clock = useNow(60_000);

	/** An answer to the person is read when it was on screen, not when it arrived. */
	const read = (x: AgentMail) => (node: Element) => {
		if (x.to !== "person" || (x.state !== "waiting" && x.state !== "delivered")) return;
		return whenOnScreen(node, () => void mail.seen(x.id));
	};
</script>

{#snippet card(x: AgentMail, title: string | undefined)}
	{@const view = stateOf(x)}
	<Card
		label={m.mail_between_agents()}
		waits={x.kind === "ask" && (x.state === "waiting" || x.state === "delivered" || x.state === "read")}
		text={x.text}
		read={read(x)}
	>
		{#snippet head()}
			<Party name={x.from} tab={x.from_tab} {here} />
			<span class="to" aria-hidden="true">→</span>
			<Party name={x.to} tab={x.to_tab} {here} />
			{#if x.kind === "ask"}<span class="kind">{m.mail_ask()}</span>{/if}
			<span class="chip {view.tone}">{view.label}</span>
			<time>{sinceWords(x.at, clock.now)}</time>
		{/snippet}
		{#snippet under()}
			{#if title}<span class="heading">{title}</span>{/if}
		{/snippet}
		{#snippet after()}
			{#if view.why}<p class="why">{view.why}</p>{/if}
		{/snippet}
	</Card>
{/snippet}

<div class="slip">
	{@render card(pair.first, heading)}
	{#if pair.reply}
		<div class="reply">{@render card(pair.reply, undefined)}</div>
	{/if}
</div>

<style>
	.slip {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
	}
	.to {
		color: var(--ca-text-secondary);
	}
	.heading {
		padding: 0 4px;
		font-size: 13px;
		font-weight: 650;
		overflow-wrap: anywhere;
	}
	.why {
		margin: 0;
		padding: 0 4px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.reply {
		margin-left: 18px;
	}
</style>
