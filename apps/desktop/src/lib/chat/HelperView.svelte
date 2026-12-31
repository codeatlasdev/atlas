<!--
	A helper's own run over the conversation that started it: the task it was given, its steps as they happen and its
	result. The helpers beside it are one press away. Escape or Back returns to the conversation, which has not moved.
-->
<script lang="ts">
	import { ArrowLeft, Bot } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { takeFocus } from "#lib/dom/node.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { HelperRun } from "./helperRun.ts";
	import Thread from "./Thread.svelte";
	import { tickWhile } from "./tick.svelte.ts";
	import type { ViewOptions } from "./view.ts";
	import { childState, duration } from "./words.ts";

	let {
		run,
		options,
		onopen,
		onback,
	}: {
		run: HelperRun;
		options: ViewOptions;
		onopen: (id: string) => void;
		onback: () => void;
	} = $props();

	const child = $derived(run.child);
	const alive = $derived(child.state === "running" || child.state === "waiting");
	const clock = tickWhile(() => alive);
	const elapsed = $derived((child.endedAt ?? clock.now) - child.startedAt);
</script>

<div
	class="helper"
	class:quiet={run.quiet}
	role="dialog"
	aria-modal="true"
	aria-label={child.name}
	tabindex="-1"
	{@attach takeFocus}
	onkeydown={(e) => {
		if (e.key !== "Escape") return;
		e.stopPropagation();
		onback();
	}}
>
	<header>
		<Button size="sm" variant="ghost" onclick={onback}>
			{#snippet leading()}<ArrowLeft size={13} />{/snippet}
			{m.common_action_back()}
		</Button>
		{#if run.beside.length > 1}
			<nav aria-label={m.chat_helper_others()}>
				{#each run.beside as other (other.id)}
					<button
						type="button"
						class="other"
						data-state={other.state}
						aria-current={other.id === child.id ? "page" : undefined}
						title={other.title ?? other.name}
						onclick={() => onopen(other.id)}><i aria-hidden="true"></i><span>{other.name}</span></button
					>
				{/each}
			</nav>
		{:else}
			<Bot size={14} aria-hidden="true" />
			<span class="name">{child.name}</span>
			<span class="grow"></span>
		{/if}
		<span class="state" data-state={child.state}>{childState(child.state)}</span>
		{#if alive || elapsed > 0}<span class="time">{duration(elapsed)}</span>{/if}
	</header>
	{#key child.id}
		<Thread turns={[run.turn]} {options} actions={{ openChild: (c) => onopen(c.id) }} fromTop />
	{/key}
	{#if run.quiet && alive}<p>{m.chat_helper_quiet()}</p>{/if}
</div>

<style>
	.helper {
		--chat-accent: var(--ca-brand-main);
		position: absolute;
		inset: 0;
		z-index: 1;
		display: flex;
		flex-direction: column;
		min-height: 0;
		background: var(--ca-surface-base);
		outline: none;
	}
	/* What is still missing is said right under the task, not at the end of an empty pane. */
	.quiet > :global(.wrap) {
		flex: 0 1 auto;
	}
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		padding: 4px 12px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		font-size: 12px;
	}
	header > :global(*) {
		flex: none;
	}
	header > nav {
		flex: 1;
		display: flex;
		gap: 2px;
		min-width: 0;
		overflow-x: auto;
		scrollbar-width: none;
	}
	.name {
		font-weight: 600;
	}
	header > .grow {
		flex: 1;
	}
	.other {
		flex: none;
		display: flex;
		align-items: center;
		gap: 6px;
		max-width: 180px;
		padding: 4px 9px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.other span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.other:hover {
		color: var(--ca-text-primary);
	}
	.other[aria-current] {
		background: var(--ca-vibrancy-fill);
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	i {
		flex: none;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--ca-text-secondary);
	}
	.other[data-state="running"] i {
		background: var(--ca-brand-main);
	}
	.other[data-state="waiting"] i {
		background: var(--ca-semantic-warning);
	}
	.other[data-state="done"] i {
		background: var(--ca-semantic-success);
	}
	.other[data-state="failed"] i {
		background: var(--ca-semantic-error);
	}
	.state,
	.time {
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
	}
	.state[data-state="running"] {
		color: var(--ca-brand-main);
	}
	.state[data-state="failed"] {
		color: var(--ca-semantic-error);
	}
	p {
		width: 100%;
		max-width: 776px;
		margin: 0 auto;
		padding: 0 20px 20px;
		box-sizing: border-box;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
</style>
