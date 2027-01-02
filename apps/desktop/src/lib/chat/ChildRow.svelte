<!--
	A helper or a delegated task (T7): who (face for a crewmate) and what it was given, its clock and how it stands; under
	it, while it works, what it does now. A failed one says why, in full enough to act on. Pressing it opens its own run.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { Bot, ChevronRight, SquareTerminal } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { ChildItem, ToolItem } from "./model.ts";
	import { callText, childState, duration } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let {
		item,
		now,
		said,
		onopen,
		onstop,
	}: {
		item: ChildItem;
		now?: ToolItem | undefined;
		/** The last line it wrote. */
		said?: string | undefined;
		onopen?: ((c: ChildItem) => void) | undefined;
		onstop?: ((c: ChildItem) => void) | undefined;
	} = $props();

	const alive = $derived(item.state === "running" || item.state === "waiting");
	const clock = tickWhile(() => alive);
	const elapsed = $derived((item.endedAt ?? clock.now) - item.startedAt);
	const kind = $derived(
		item.childKind === "delegation"
			? m.chat_delegation()
			: item.childKind === "background"
				? m.chat_background()
				: m.chat_subagent(),
	);
	const failed = $derived(item.state === "failed");
	/** The last thing heard of it: why it failed, its result, what it does now. */
	const heard = $derived(
		failed
			? item.result || said || m.chat_child_silent()
			: alive
				? now
					? callText(now, true)
					: said
				: (item.result ?? said),
	);
</script>

<div class="row" data-child={item.id}>
	<button
		type="button"
		class="child"
		data-state={item.state}
		disabled={!onopen}
		onclick={() => onopen?.(item)}
	>
		<span class="face" class:crew={item.childKind === "delegation" && !item.chat} aria-hidden="true">
			{#if item.chat && item.agent}
				<AgentLogo agent={item.agent} size={15} />
			{:else if item.childKind === "delegation"}
				<CrewmateFace seed={item.task?.crewmate || item.name} state={alive ? "working" : "idle"} size={20} />
			{:else if item.childKind === "background"}
				<SquareTerminal size={14} />
			{:else}
				<Bot size={14} />
			{/if}
		</span>
		<span class="words">
			<span class="first">
				<span class="who" title={kind}><b>{item.name}</b><span class="sr"> {kind}</span></span>
				<span class="title" title={item.title}>{item.title ?? ""}</span>
				<span class="end">
					<span class="state">{childState(item.state, item.childKind === "background")}</span>
					<!-- One event only: how long it ran is not known. -->
					{#if alive || elapsed > 0}<span class="time">{duration(elapsed)}</span>{/if}
					{#if failed && onopen}<span class="open">{m.common_action_open()}</span>{/if}
					{#if onopen}<ChevronRight size={14} aria-hidden="true" />{/if}
				</span>
			</span>
			{#if heard}<span class="doing">{heard}</span>{/if}
		</span>
	</button>
	{#if alive && onstop}
		<Button size="sm" variant="ghost" tone="neutral" onclick={() => onstop(item)}>{m.chat_stop()}</Button>
	{/if}
</div>

<style>
	.row {
		display: flex;
		align-items: flex-start;
		gap: 4px;
	}
	.child {
		display: flex;
		align-items: flex-start;
		gap: 8px;
		flex: 1;
		min-width: 0;
		margin: 0 -8px;
		padding: 5px 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 13px;
		line-height: 20px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.child:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
	}
	.face {
		position: relative;
		top: 0.75px;
		flex: none;
		display: grid;
		place-items: center;
		width: 20px;
		height: 20px;
		color: var(--ca-text-secondary);
	}
	/* A crewmate's face sits low in its box: on the middle of the capitals beside it. */
	.face.crew {
		top: -1px;
	}
	.words {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.first {
		display: flex;
		align-items: baseline;
		gap: 8px;
		min-width: 0;
	}
	.who {
		flex: none;
		max-width: 45%;
	}
	.who,
	.title,
	.doing {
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
	.title {
		flex: 1;
		min-width: 0;
	}
	.doing {
		font-size: 12.5px;
		line-height: 18px;
		color: var(--ca-text-secondary);
	}
	.end {
		flex: none;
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
		color: color-mix(in oklab, var(--chat-accent) 75%, var(--ca-text-primary));
	}
	.child[data-state="waiting"] .state {
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	.child[data-state="failed"] .state,
	.child[data-state="failed"] .doing {
		color: color-mix(in oklab, var(--ca-semantic-error) 70%, var(--ca-text-primary));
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
