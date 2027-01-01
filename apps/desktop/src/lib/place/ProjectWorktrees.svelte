<script lang="ts">
	/**
	 * The project's other copies: the ones with something in them first, then the ones that can go, with one button that
	 * removes those after naming them.
	 */
	import { untrack } from "svelte";
	import { Button, Checkbox, Skeleton } from "@codeatlasdev/ui";
	import { ChevronRight } from "@lucide/svelte";
	import { sidebar } from "#lib/components/sidebar/state.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { primaryKey } from "#lib/keys.ts";
	import { openWork } from "#lib/stores/openAgents.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { ProjectView } from "#lib/api.ts";
	import { kept, readKept } from "./worktreeFacts.svelte.ts";
	import WorktreeLine from "./WorktreeLine.svelte";

	let { project }: { project: ProjectView } = $props();

	/** Fewer than this many empty copies are shown; more are folded behind their number. */
	const FOLD_OVER = 4;
	/** The ones with work in them: the latest this many, the rest behind their number. */
	const USED_SHOWN = 6;
	/** How long the list waits for git before it takes its order; what is unanswered counts as work. */
	const WAIT_MS = 4000;

	const copies = $derived(store.projects.filter((p) => p.parent === project.id));
	const ids = $derived(copies.map((p) => p.id).join("\n"));
	$effect(() => {
		void ids;
		return untrack(() => readKept(copies.filter((p) => !p.missing).map((p) => p.id)));
	});

	const work = $derived(openWork());
	/** A terminal, a conversation, a file or a page of the person's. */
	const inUse = $derived(
		new Set(
			ws.doc.tabs
				.filter((t) => t.agent || t.pty || t.kind === "editor" || t.kind === "browser" || t.kind === "chat")
				.map((t) => t.worktreeId),
		),
	);
	const isEmpty = (p: ProjectView) =>
		!p.missing &&
		kept.get(p.id) === null &&
		!inUse.has(p.id) &&
		!p.running &&
		!p.pinned &&
		!ws.worktree(p.id)?.linkedPr;

	/** The empty ones, taken once: a row never jumps from one part of the list to the other under the pointer. */
	let empty = $state.raw<ReadonlySet<string> | null>(null);
	let late = $state(false);
	$effect(() => {
		const timer = setTimeout(() => (late = true), WAIT_MS);
		return () => clearTimeout(timer);
	});
	$effect(() => {
		if (empty || !(late || copies.every((p) => p.missing || kept.has(p.id)))) return;
		empty = untrack(() => new Set(copies.filter(isEmpty).map((p) => p.id)));
	});

	let archived = $state(false);
	let unfolded = $state(false);
	let allUsed = $state(false);
	const hasArchived = $derived(copies.some((p) => ws.worktree(p.id)?.archived));
	const shown = $derived(
		copies
			.filter((p) => archived || !ws.worktree(p.id)?.archived)
			.toSorted(
				(a, b) =>
					Number(b.pinned) - Number(a.pinned) ||
					(ws.worktree(b.id)?.lastActivityAt ?? 0) - (ws.worktree(a.id)?.lastActivityAt ?? 0),
			),
	);
	const used = $derived(shown.filter((p) => !empty?.has(p.id)));
	const spare = $derived(shown.filter((p) => empty?.has(p.id)));
	/** Asked again as it is now: one that got work since the order was taken is not offered. */
	const removable = $derived(spare.filter(isEmpty).map((p) => p.id));
	const open = (id: string) => work.filter((a) => a.at === id).map((a) => a.name);

	let hovered: string | null = null;
	function onkeydown(e: KeyboardEvent) {
		if (!(primaryKey(e) && e.shiftKey && e.key === "Backspace")) return;
		const picked = Object.keys(sidebar.multi).filter((k) => sidebar.multi[k]);
		const chosen = picked.length ? picked : hovered ? [hovered] : [];
		if (!chosen.length) return;
		e.preventDefault();
		sidebar.askDelete(chosen);
	}
</script>

<svelte:window {onkeydown} />

{#snippet line(p: ProjectView)}
	<WorktreeLine {p} open={open(p.id)} kept={kept.get(p.id)} onhover={(id) => (hovered = id)} />
{/snippet}

<section aria-labelledby="worktrees-title">
	<div class="head">
		<h3 id="worktrees-title">{m.place_worktrees_title()} <span>{copies.length}</span></h3>
		{#if hasArchived}<Checkbox bind:checked={archived} label={m.sidebar_show_archived()} />{/if}
	</div>
	{#if !empty}
		<div class="loading" aria-busy="true" aria-label={m.common_state_loading()}>
			{#each { length: Math.min(copies.length, 6) }, i (i)}<Skeleton variant="rounded" height={28} />{/each}
		</div>
	{:else}
		{#if used.length}
			<ul>
				{#each allUsed ? used : used.slice(0, USED_SHOWN) as p (p.id)}{@render line(p)}{/each}
			</ul>
			{#if used.length > USED_SHOWN}
				<button class="fold" aria-expanded={allUsed} onclick={() => (allUsed = !allUsed)}>
					<ChevronRight size={13} class="chev {allUsed ? 'open' : ''}" />
					{allUsed ? m.chat_show_less() : m.place_worktrees_more({ count: used.length - USED_SHOWN })}
				</button>
			{/if}
		{/if}
		{#if spare.length}
			<div class="spare">
				{#if spare.length > FOLD_OVER}
					<button class="fold" aria-expanded={unfolded} onclick={() => (unfolded = !unfolded)}>
						<ChevronRight size={13} class="chev {unfolded ? 'open' : ''}" />
						{m.place_worktrees_empty({ count: spare.length })}
					</button>
				{:else}
					<span class="fold">{m.place_worktrees_empty({ count: spare.length })}</span>
				{/if}
				{#if removable.length}
					<Button size="sm" variant="outlined" onclick={() => sidebar.askDelete(removable)}>
						{m.place_worktrees_remove_empty()}
					</Button>
				{/if}
			</div>
			{#if spare.length <= FOLD_OVER || unfolded}
				<ul>
					{#each spare as p (p.id)}{@render line(p)}{/each}
				</ul>
			{/if}
		{/if}
	{/if}
</section>

<style>
	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		min-height: 24px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	h3 {
		margin: 0 0 4px;
		padding: 0 10px;
		font-size: 12px;
		font-weight: 650;
	}
	h3 span {
		margin-left: 4px;
		font-weight: 500;
		font-variant-numeric: tabular-nums;
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.loading {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.spare {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		margin-top: 8px;
	}
	.fold {
		display: flex;
		flex: 1;
		align-items: center;
		gap: 6px;
		min-width: 0;
		padding: 6px 10px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	button.fold:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.fold :global(.chev) {
		flex: none;
		transition: transform var(--dur-fast) var(--ease);
	}
	.fold :global(.chev.open) {
		transform: rotate(90deg);
	}
	@media (prefers-reduced-motion: reduce) {
		.fold :global(.chev) {
			transition: none;
		}
	}
</style>
