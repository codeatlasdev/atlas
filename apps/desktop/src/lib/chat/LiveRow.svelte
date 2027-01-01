<!--
	The one live row of a running turn (T2): what is happening now, its subject and, after three seconds, its clock. It
	is the only thing that moves in the chat. Waiting for the person, a refusal and a lost connection look nothing like
	work: they stand still and take their own colour.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { CircleAlert, Hand, SquareTerminal, WifiOff } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { untrack } from "svelte";
	import Lines from "./Lines.svelte";
	import { previewOf } from "./tools.ts";
	import type { Live } from "./view.ts";
	import { callText, duration, liveText, quietText } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let {
		live: latest,
		onterminal,
		onstop,
		text,
		side,
	}: {
		live: Live;
		/** The place's own words for what goes on, and what it offers beside them. */
		text?: string | undefined;
		side?: Snippet | undefined;
		/** The ways out of an engine that says nothing, each only where the place has it. */
		onterminal?: (() => void) | undefined;
		onstop?: (() => void) | undefined;
	} = $props();

	// A label holds at least 400 ms: calls that last a blink would make it flicker. What waits for a person does not.
	let live = $state.raw(untrack(() => latest));
	let changed = 0;
	$effect(() => {
		const next = latest;
		const wait = next.kind === "needs" || next.kind === "stopping" ? 0 : changed + 400 - performance.now();
		if (wait <= 0) {
			live = next;
			changed = performance.now();
			return;
		}
		const later = setTimeout(() => ((live = next), (changed = performance.now())), wait);
		return () => clearTimeout(later);
	});

	const tone = $derived(
		live.kind === "needs"
			? "needs"
			: live.kind === "retrying" || live.kind === "silent" || live.kind === "offline"
				? "warn"
				: live.kind === "waiting"
					? "waiting"
					: "work",
	);
	const since = $derived("since" in live ? live.since : undefined);
	const clock = tickWhile(() => since !== undefined || live.kind === "retrying");
	const elapsed = $derived(since === undefined ? 0 : clock.now - since);
	// A silent engine is said, never animated over.
	const quiet = $derived((live.kind === "working" || live.kind === "thinking") && elapsed >= 30_000);
	// After five minutes of it the row is a card with the ways out (activity.md R8). A call that runs is not silence.
	const stalled = $derived((quiet || live.kind === "silent") && elapsed >= 300_000);
	const parallel = $derived(live.kind === "call" ? live.calls.slice(1) : []);
	const preview = $derived(live.kind === "call" ? previewOf(live.call) : []);
</script>

{#if stalled}
	<div class="stalled" data-kind="stalled">
		<CircleAlert size={14} aria-hidden="true" />
		<span class="said">{quietText(live, elapsed)}</span>
		<span class="ways">
			{#if onterminal}<Button size="sm" variant="outlined" tone="neutral" onclick={onterminal}>
					{#snippet leading()}<SquareTerminal size={13} />{/snippet}
					{m.project_chat_first_terminal()}
				</Button>{/if}
			{#if onstop}<Button size="sm" onclick={onstop}>{m.chat_stop()}</Button>{/if}
		</span>
	</div>
{:else}
	<div class="live" data-tone={quiet ? "waiting" : tone} data-kind={live.kind}>
		<span class="mark" aria-hidden="true">
			{#if tone === "needs"}
				<Hand size={14} />
			{:else if live.kind === "offline"}
				<WifiOff size={14} />
			{:else if tone === "warn"}
				<CircleAlert size={14} />
			{:else}
				<i></i>
			{/if}
		</span>
		<span class="what" title={live.kind === "call" ? live.call.full : undefined}
			>{text ?? (quiet ? quietText(live, elapsed) : liveText(live, clock.now))}</span
		>
		{@render side?.()}
		{#if live.files && tone === "work" && !quiet}
			<span class="side clock">
				{m.chat_files({ count: live.files.count })}
				{#if live.files.added || live.files.removed}
					<span class="plus">+{formatNumber(live.files.added)}</span>
					<span class="minus">−{formatNumber(live.files.removed)}</span>
				{/if}
			</span>
		{/if}
		{#if elapsed >= 3000 && !quiet}
			<span class="side clock">{duration(elapsed)}</span>
		{/if}
	</div>
{/if}
{#if parallel.length || preview.length}
	<div class="under">
		{#each parallel.slice(0, 2) as call (call.id)}
			<div class="also">
				<span>{callText(call, true)}</span>
				{#if clock.now - call.startedAt >= 3000}<span class="clock"
						>{duration(clock.now - call.startedAt)}</span
					>{/if}
			</div>
		{/each}
		{#if parallel.length > 2}<div class="also">{m.chat_more_lines({ count: parallel.length - 2 })}</div>{/if}
		{#if preview.length}<Lines lines={preview} />{/if}
	</div>
{/if}

<style>
	.stalled {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px 10px;
		padding: 10px 14px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 26%, transparent);
		border-radius: 12px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.stalled :global(> svg) {
		flex: none;
		color: var(--ca-semantic-warning);
	}
	.said {
		flex: 1;
		min-width: 160px;
	}
	.ways {
		display: flex;
		gap: 6px;
	}
	.live {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		padding: 6px 0;
		font-size: 13.5px;
		font-weight: 500;
		color: var(--ca-text-primary);
	}
	.mark {
		flex: none;
		display: grid;
		place-items: center;
		width: 16px;
		height: 16px;
		color: var(--chat-accent);
	}
	.mark i {
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: currentColor;
	}
	.under {
		display: flex;
		flex-direction: column;
		gap: 2px;
		margin-left: 26px;
		min-width: 0;
	}
	.also {
		display: flex;
		gap: 10px;
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.also span:first-child {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.what {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.side {
		flex: none;
		font-weight: 400;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.clock {
		font-variant-numeric: tabular-nums;
	}
	.plus {
		color: color-mix(in oklab, var(--ca-semantic-success) 75%, var(--ca-text-primary));
	}
	.minus {
		color: color-mix(in oklab, var(--ca-semantic-error) 75%, var(--ca-text-primary));
	}
	.live[data-tone="needs"] {
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.live[data-tone="needs"] .mark,
	.live[data-tone="warn"] .mark {
		color: var(--ca-semantic-warning);
	}
	.live[data-tone="waiting"] .mark {
		color: var(--ca-text-secondary);
	}
	/* The one loop of the chat: opacity and transform only, so nothing repaints (activity.md R9). */
	.live[data-tone="work"] .mark i {
		animation: breathe 1.6s ease-in-out infinite;
	}
	@keyframes breathe {
		50% {
			opacity: 0.35;
			transform: scale(0.75);
		}
	}
</style>
