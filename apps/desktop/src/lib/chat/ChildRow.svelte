<!--
	A helper or a delegated task (T7): who (face for a crewmate), what it does now, its clock and how it ended. Pressing
	it opens its own run.
-->
<script lang="ts">
	import { Bot, ChevronRight, SquareTerminal } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { ChildItem, ToolItem } from "./model.ts";
	import { callText, duration } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let {
		item,
		now,
		said,
		onopen,
	}: {
		item: ChildItem;
		now?: ToolItem | undefined;
		/** The last line it wrote. */
		said?: string | undefined;
		onopen?: ((c: ChildItem) => void) | undefined;
	} = $props();

	const alive = $derived(item.state === "running" || item.state === "waiting");
	const clock = tickWhile(() => alive);
	const elapsed = $derived((item.endedAt ?? clock.now) - item.startedAt);
	const state = $derived(
		item.state === "running"
			? m.chat_working()
			: item.state === "waiting"
				? m.chat_state_waiting()
				: item.state === "done"
					? m.chat_state_done()
					: item.state === "failed"
						? m.chat_failed()
						: item.state === "cancelled"
							? m.chat_stopped()
							: m.chat_call_unknown(),
	);
	const kind = $derived(
		item.childKind === "delegation"
			? m.chat_delegation()
			: item.childKind === "background"
				? m.chat_background()
				: m.chat_subagent(),
	);
	const doing = $derived(now ? callText(now, true) : (item.result ?? said ?? item.title ?? ""));
</script>

<button type="button" class="child" data-state={item.state} disabled={!onopen} onclick={() => onopen?.(item)}>
	<span class="face" aria-hidden="true">
		{#if item.childKind === "delegation"}
			<CrewmateFace seed={item.task?.crewmate || item.name} state={alive ? "working" : "idle"} size={28} />
		{:else if item.childKind === "background"}
			<SquareTerminal size={16} />
		{:else}
			<Bot size={16} />
		{/if}
	</span>
	<span class="body">
		<span class="top"><b>{item.name}</b> <span class="kind">{kind}</span></span>
		{#if doing}<span class="doing">{doing}</span>{/if}
	</span>
	<span class="end">
		<span class="state">{state}</span>
		<!-- One event only: how long it ran is not known. -->
		{#if alive || elapsed > 0}<span class="time">{duration(elapsed)}</span>{/if}
		{#if onopen}<ChevronRight size={14} aria-hidden="true" />{/if}
	</span>
</button>

<style>
	.child {
		display: flex;
		align-items: flex-start;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 8px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		background: var(--ca-surface-raised);
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.child:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
	}
	.face {
		flex: none;
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		margin-top: -3.25px;
		color: var(--ca-text-secondary);
	}
	.body {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
	}
	.end {
		display: inline-block;
		flex: none;
		white-space: nowrap;
		font-size: 12px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	.time {
		margin-left: 6px;
	}
	/* In the line of the words, on the middle of their capitals: no margin to tune per screen. */
	.end > :global(svg) {
		display: inline-block;
		margin-left: 6px;
		vertical-align: calc(0.5cap - 7px);
	}
	.kind {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.doing {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.child[data-state="running"] .state {
		color: var(--chat-accent);
	}
	.child[data-state="waiting"] .state {
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.child[data-state="failed"] .state {
		color: var(--ca-semantic-error);
	}
</style>
