<!--
	A message between this chat's agent and another that the thread does not say as words: what was sent from here, and
	what has not arrived. One line at its time; a press opens all of it.
-->
<script lang="ts">
	import { ChevronRight } from "@lucide/svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import MessageText from "#lib/chat/MessageText.svelte";
	import { sinceWords } from "#lib/computers/view.ts";
	import { m } from "#lib/i18n/m.ts";
	import { mail as store } from "./mail.svelte.ts";
	import { whenOnScreen } from "./onScreen.ts";
	import Party from "./Party.svelte";
	import type { AgentMail } from "./types.ts";
	import { stateOf } from "./view.ts";

	let { mail: x, here }: { mail: AgentMail; here: string } = $props();

	const clock = useNow(60_000);
	const mine = $derived(x.from === "person");
	const sent = $derived(x.from_tab === here);
	// The person's own message is said by whom it went to.
	const other = $derived(sent || mine ? x.to : x.from);
	const view = $derived(stateOf(x));
	const waits = $derived(x.kind === "ask" && (x.state === "delivered" || x.state === "read"));
	const first = $derived(x.text.trimStart().split("\n", 1)[0]!);
	let open = $state(false);

	/** An answer to the person is read when it was on screen, not when it arrived. */
	const read = (node: Element) => {
		if (x.to !== "person" || (x.state !== "waiting" && x.state !== "delivered")) return;
		return whenOnScreen(node, () => void store.seen(x.id));
	};
</script>

<article class="line {view.tone}" aria-label={m.mail_between_agents()} {@attach read}>
	<div class="row">
		<button type="button" class="chev" class:open aria-expanded={open} onclick={() => (open = !open)}>
			<ChevronRight size={13} aria-hidden="true" />
			<span class="what">
				{mine
					? m.chat_from_person()
					: sent
						? x.kind === "ask"
							? m.chat_from_asked()
							: m.chat_from_sent()
						: x.reply_to
							? m.chat_from_answer()
							: x.kind === "ask"
								? m.chat_from_question()
								: m.chat_from_message()}
			</span>
		</button>
		<Party name={other} tab={sent || mine ? x.to_tab : x.from_tab} {here} />
		{#if !open}<button type="button" class="peek" tabindex="-1" onclick={() => (open = true)}>{first}</button
			>{:else}<span class="peek"></span>{/if}
		<span class="state {waits ? 'warning' : view.tone}">{waits ? m.chat_from_unanswered() : view.label}</span>
		<time>{sinceWords(x.at, clock.now)}</time>
	</div>
	{#if view.why}<p class="why">{view.why}</p>{/if}
	{#if open}<div class="all ca-selectable"><MessageText text={x.text} /></div>{/if}
</article>

<style>
	.line {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}
	button {
		border: 0;
		background: none;
		padding: 0;
		font: inherit;
		color: inherit;
		cursor: default;
	}
	button:hover {
		color: var(--ca-text-primary);
	}
	.chev {
		display: flex;
		align-items: center;
		gap: 4px;
		flex: none;
		white-space: nowrap;
	}
	.chev :global(svg) {
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open :global(svg) {
		transform: rotate(90deg);
	}
	.row :global(.party) {
		flex: 0 1 auto;
		max-width: 40%;
	}
	.peek {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		text-align: left;
	}
	.state {
		flex: none;
		font-weight: 600;
		white-space: nowrap;
	}
	.warning {
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.state.success {
		color: color-mix(in oklab, var(--ca-semantic-success) 70%, var(--ca-text-primary));
	}
	.state.error {
		color: color-mix(in oklab, var(--ca-semantic-error) 70%, var(--ca-text-primary));
	}
	time {
		flex: none;
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.why {
		margin: 0;
		padding-left: 17px;
	}
	.line.error .why {
		color: color-mix(in oklab, var(--ca-semantic-error) 70%, var(--ca-text-primary));
	}
	.all {
		margin-left: 6px;
		padding: 2px 0 2px 11px;
		border-left: 2px solid var(--ca-outline-default);
		color: var(--ca-text-primary);
		font-size: 13px;
	}
</style>
