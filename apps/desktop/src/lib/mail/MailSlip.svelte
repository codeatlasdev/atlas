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
	import Party from "./Party.svelte";
	import Route from "./Route.svelte";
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

{#snippet line(x: AgentMail)}
	{@const view = stateOf(x)}
	<div class="who">
		<Party name={x.from} tab={x.from_tab} {here} />
		<Route step={view.step} tone={view.tone} />
		<Party name={x.to} tab={x.to_tab} {here} />
		<span class="state {view.tone}">{view.label}</span>
		<time class="time">{sinceWords(x.at, clock.now)}</time>
	</div>
	<p class="text ca-selectable" {@attach read(x)}>{x.text}</p>
	{#if view.why}<p class="why">{view.why}</p>{/if}
{/snippet}

<article class="slip" class:ask={pair.first.kind === "ask"} aria-label={m.mail_between_agents()}>
	{#if heading}<span class="heading">{heading}</span>
	{:else if pair.first.kind === "ask"}<span class="kind">{m.mail_ask()}</span>{/if}
	{@render line(pair.first)}
	{#if pair.reply}
		<div class="reply">
			{@render line(pair.reply)}
		</div>
	{/if}
</article>

<style>
	.slip {
		display: flex;
		flex-direction: column;
		gap: 3px;
		padding: 7px 10px 8px;
		border: 1px dashed var(--ca-outline-default);
		border-radius: 10px;
		font-size: 12px;
		min-width: 0;
		background: color-mix(in oklab, var(--ca-surface-raised) 55%, transparent);
		text-align: left;
	}
	.kind {
		font-size: 10.5px;
		font-weight: 700;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--ca-text-secondary);
	}
	.heading {
		font-size: 13px;
		font-weight: 650;
		overflow-wrap: anywhere;
	}
	.who {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 2px 6px;
		min-width: 0;
	}
	.state {
		margin-left: auto;
		font-weight: 600;
		white-space: nowrap;
		color: var(--ca-text-secondary);
	}
	.warning {
		color: var(--ca-semantic-warning);
	}
	.success {
		color: var(--ca-semantic-success);
	}
	.error {
		color: var(--ca-semantic-error);
	}
	.time {
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.text {
		margin: 0;
		padding: 0 4px;
		font-size: 13px;
		line-height: 1.45;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-line-clamp: 6;
		line-clamp: 6;
		-webkit-box-orient: vertical;
		overflow: hidden;
		color: var(--ca-text-primary);
	}
	.why {
		margin: 0;
		padding: 0 4px;
		color: var(--ca-text-secondary);
	}
	.reply {
		display: flex;
		flex-direction: column;
		gap: 3px;
		margin: 4px 0 0 6px;
		padding-left: 10px;
		border-left: 2px solid var(--ca-outline-default);
	}
</style>
