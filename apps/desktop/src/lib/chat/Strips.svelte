<!--
	Above the message box, only while something is alive: what runs (T8), each with its state, clock and Stop, and where
	the plan stands (T9). Both are empty the moment the events say it ended.
-->
<script lang="ts">
	import { ChevronUp, ListTodo } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import type { ChildItem } from "./model.ts";
	import type { TurnView } from "./view.ts";
	import { childState, duration } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let {
		running,
		plan,
		onstop,
		onopen,
	}: {
		running: ChildItem[];
		plan?: TurnView["plan"];
		onstop?: ((child: ChildItem) => void) | undefined;
		onopen?: ((child: ChildItem) => void) | undefined;
	} = $props();

	let open = $state(false);
	let strips: HTMLElement | undefined = $state();
	/** The helpers whose row is on screen now. */
	let inSight = $state.raw<ReadonlySet<string>>(new Set());
	$effect(() => {
		const chat = strips?.closest("[data-chat]");
		if (!chat || !running.length || typeof IntersectionObserver === "undefined") return;
		const seen = new Set<string>();
		const io = new IntersectionObserver((entries) => {
			for (const e of entries) {
				const id = (e.target as HTMLElement).dataset.child!;
				if (e.isIntersecting) seen.add(id);
				else seen.delete(id);
			}
			inSight = new Set(seen);
		});
		for (const c of running) {
			const row = chat.querySelector(`[data-child="${CSS.escape(c.id)}"]`);
			if (row) io.observe(row);
		}
		return () => io.disconnect();
	});
	/** Open, it stays: the person is using it. */
	const repeated = $derived(!open && running.every((c) => inSight.has(c.id)));
	const waiting = $derived(running.filter((c) => c.state === "waiting").length);
	const clock = tickWhile(() => running.length === 1 || (open && running.length > 0));
</script>

{#if running.length || plan}
	<div class="strips" bind:this={strips}>
		{#if plan}
			<div class="plan">
				<ListTodo size={13} aria-hidden="true" />
				<b>{m.chat_plan_progress({ at: plan.at, total: plan.total })}</b>
				<span class="text">{plan.text}</span>
			</div>
		{/if}
		{#if running.length}
			<!-- Kept in the tree while its rows are in sight, so that the box does not jump as they scroll. -->
			<button class:repeated type="button" class="count" aria-expanded={open} onclick={() => (open = !open)}>
				<i aria-hidden="true"></i>
				{m.chat_running_count({ count: running.length - waiting })}
				{#if waiting}· {m.chat_waiting_count({ count: waiting })}{/if}
				{#if running.length === 1}
					<span class="one">· {running[0]!.title || running[0]!.name}</span>
					<span>· {duration(clock.now - running[0]!.startedAt)}</span>
				{/if}
				<span class="chev" class:open aria-hidden="true"><ChevronUp size={13} /></span>
			</button>
			{#if open}
				<ul>
					{#each running as child (child.id)}
						<li>
							<span class="text"><b>{child.name}</b> {child.title ?? ""}</span>
							<span class="side">{childState(child.state, child.childKind === "background")}</span>
							<span class="side">{duration(clock.now - child.startedAt)}</span>
							{#if onopen}
								<Button size="sm" variant="ghost" tone="neutral" onclick={() => onopen(child)}
									>{m.common_action_open()}</Button
								>
							{/if}
							{#if onstop}
								<Button size="sm" variant="ghost" tone="neutral" onclick={() => onstop(child)}
									>{m.chat_stop()}</Button
								>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.repeated {
		visibility: hidden;
	}
	.one {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.strips {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 0 4px;
		font-size: 12.5px;
	}
	.plan {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		color: var(--ca-text-secondary);
	}
	b {
		flex: none;
		font-weight: 500;
		color: var(--ca-text-primary);
	}
	.text {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.count {
		display: inline-flex;
		align-items: center;
		align-self: flex-start;
		gap: 8px;
		padding: 2px 0;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	i {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--chat-accent);
	}
	.chev {
		display: grid;
		transform: rotate(180deg);
	}
	.chev.open {
		transform: none;
	}
	ul {
		max-height: 160px;
		overflow-y: auto;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		padding: 2px 0;
	}
	li .text {
		flex: 1;
	}
	.side {
		flex: none;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
</style>
