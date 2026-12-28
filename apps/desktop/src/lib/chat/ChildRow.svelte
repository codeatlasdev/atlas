<!--
	A helper or a delegated task (T7), on one line: who (face for a crewmate), what it does now, its clock and how it
	ended. A failed one says why, in full enough to act on. Pressing it opens its own run.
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
	const failed = $derived(item.state === "failed");
	const doing = $derived(
		failed
			? item.result || said || m.chat_child_silent()
			: now
				? callText(now, true)
				: (item.result ?? said ?? item.title ?? ""),
	);
</script>

<button type="button" class="child" data-state={item.state} disabled={!onopen} onclick={() => onopen?.(item)}>
	<span class="face" class:crew={item.childKind === "delegation"} aria-hidden="true">
		{#if item.childKind === "delegation"}
			<CrewmateFace seed={item.task?.crewmate || item.name} state={alive ? "working" : "idle"} size={20} />
		{:else if item.childKind === "background"}
			<SquareTerminal size={14} />
		{:else}
			<Bot size={14} />
		{/if}
	</span>
	<span class="who" title={kind}><b>{item.name}</b><span class="sr"> {kind}</span></span>
	<span class="doing">{doing}</span>
	<span class="end">
		<span class="state">{state}</span>
		<!-- One event only: how long it ran is not known. -->
		{#if alive || elapsed > 0}<span class="time">{duration(elapsed)}</span>{/if}
		{#if failed && onopen}<span class="open">{m.common_action_open()}</span>{/if}
		{#if onopen}<ChevronRight size={14} aria-hidden="true" />{/if}
	</span>
</button>

<style>
	.child {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 2px 8px;
		width: 100%;
		min-width: 0;
		padding: 4px 0;
		border: 0;
		background: none;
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
		align-self: center;
		display: grid;
		place-items: center;
		width: 20px;
		height: 20px;
		color: var(--ca-text-secondary);
	}
	/* A crewmate's face sits low in its box: on the middle of the capitals beside it. */
	.face.crew {
		position: relative;
		top: -1px;
	}
	.who {
		flex: none;
		max-width: 40%;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
	}
	.doing {
		flex: 1 1 140px;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.end {
		flex: none;
		margin-left: auto;
		white-space: nowrap;
		font-size: 12px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	.time,
	.open {
		margin-left: 6px;
	}
	.open {
		text-decoration: underline;
		color: var(--ca-text-primary);
	}
	/* In the line of the words, on the middle of their capitals: no margin to tune per screen. */
	.end > :global(svg) {
		display: inline-block;
		margin-left: 6px;
		vertical-align: calc(0.5cap - 7px);
	}
	.child[data-state="running"] .state {
		color: var(--chat-accent);
	}
	.child[data-state="waiting"] .state {
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.child[data-state="failed"] .state,
	.child[data-state="failed"] .doing {
		color: var(--ca-semantic-error);
	}
	.child[data-state="failed"] .doing {
		white-space: normal;
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
	}
</style>
