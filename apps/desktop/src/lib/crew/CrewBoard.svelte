<script lang="ts">
	/**
	 * CrewBoard — Kanban view of all crewmates' tasks across every reachable host.
	 * Four columns: Queued · Working · Needs you · Done (today only). "Needs you" is what the attention list holds, the
	 * same as the strip and the Needs you view. Replaces the right panel (CrewmateView) when crewView === 'board'.
	 */
	import { onMount } from "svelte";
	import { Button, Skeleton } from "@codeatlasdev/ui";
	import { clock } from "#lib/clock.svelte.ts";
	import { flip } from "svelte/animate";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { attentionOf, boardColumns, entryFor } from "#lib/crew/board.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import BackToProjects from "#lib/crew/workspace/BackToProjects.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { reducedMotion } from "#lib/crew/motion.ts";
	import { BoardFilters } from "#lib/crew/board/boardFilters.svelte.ts";
	import BoardToolbar from "#lib/crew/board/BoardToolbar.svelte";
	import BoardCard from "#lib/crew/board/BoardCard.svelte";
	import type { BoardCard as Card } from "#lib/crew/board.ts";
	import { lookupOf } from "#lib/crew/delegation.ts";
	import { m } from "#lib/i18n/m.ts";
	import Art from "#lib/art/Art.svelte";

	// ─── clock ────────────────────────────────────────────────────────────────

	let now = $state(Date.now());
	$effect(() => clock.every(1000, () => (now = Date.now())));

	// ─── board data ───────────────────────────────────────────────────────────

	// Every visit reads the tasks again (the cards it holds show meanwhile): what finished while the board was closed
	// is not under Working, and a server that connected late has its cards.
	onMount(() => {
		crew.boardOpen = true;
		void crew.loadBoardTasks();
		void crew.loadAttention();
		return () => {
			crew.boardOpen = false;
		};
	});

	const filters = new BoardFilters(() => boardColumns(crew.boardEntries, now));
	$effect(() => filters.save());

	const allCols = $derived(
		boardColumns(crew.boardEntries, now, { ...filters.options, attention: attentionOf(crew.attention) }),
	);
	const serverName = (key: string) => crew.servers.find((s) => s.key === key)?.name ?? key;
	/** The first load, before any card is known: columns show skeletons, never "Nothing here". */
	const loading = $derived(crew.boardLoading && crew.boardEntries.length === 0);
	const nobody = $derived(crew.allCrewmates.length === 0 && !crew.boardLoading);
	const noTasks = $derived(
		!nobody && !loading && !filters.hasActive && allCols.every((c) => c.cards.length === 0),
	);
	/** The crewmates and tasks a delegated card names (its parent, what it waits for). */
	const lookup = $derived(lookupOf(crew.boardEntries));
	const columns = $derived(filters.showDone ? allCols : allCols.filter((c) => c.id !== "done"));
	const showGlobalEmpty = $derived(columns.every((c) => c.cards.length === 0) && filters.hasActive);

	/** Open the chat at this task, not just the crewmate: the conversation scrolls to it and flashes it. */
	function openCard(card: Card) {
		void crewNav.openChat(card.hostKey, card.crewmate.id, card.task.id);
	}

	const FLIP_MS = reducedMotion ? 0 : 200;
</script>

<!-- Full window now (no crewmate list beside it): the shared header keeps the window movable, holds the view switcher
     (the way back to the chat) centred, and leaves its left end, where the traffic lights sit, empty. -->
<div class="board-wrap">
	<ViewHeader>
		{#snippet start()}<span class="back"><BackToProjects /></span>{/snippet}
	</ViewHeader>

	<BoardToolbar {filters} />

	{#each crew.boardErrors as { hostKey, error } (hostKey)}
		<div class="board-banner" role="alert">
			{m.crew_run_board_tasks_error({ server: serverName(hostKey) })}
			<span class="why">{error}</span>
			<Button size="sm" variant="ghost" onclick={() => void crew.loadBoardTasks()}>
				{m.common_action_retry()}
			</Button>
		</div>
	{/each}

	{#if nobody}
		<div class="board-empty board-empty--big">
			<Art scene="no-agents" />
			{m.crew_run_board_empty_nobody()}
			<Button size="sm" onclick={() => void recruit.start()}>
				{m.crew_workspace_empty_recruit_a_crewmate()}
			</Button>
		</div>
	{:else if noTasks}
		<div class="board-empty board-empty--big">
			<Art scene="empty-board" />
			{m.crew_run_board_empty_no_tasks()}
		</div>
	{/if}

	<!-- The columns always stay (each says "Nothing here"); replacing the whole board with this line looked broken,
	     e.g. after turning off Show done. -->
	{#if showGlobalEmpty}
		<div class="board-empty">
			<span class="mark"><Art scene="filtered" size="sm" /></span>
			{m.crew_workspace_board_no_tasks_match_these_filters()}
			<button class="empty-clear" onclick={() => filters.clear()}>
				{m.crew_workspace_board_clear_filters()}
			</button>
		</div>
	{/if}
	<div class="board" aria-label={m.crew_workspace_board_crew_board()}>
		{#each columns as col (col.id)}
			<!-- Beside columns with cards, an empty one is a strip with its name. -->
			{@const strip = !loading && col.cards.length === 0 && columns.some((c) => c.cards.length > 0)}
			<div class="column" class:strip data-col={col.id}>
				<div class="col-header">
					<span class="col-label">{col.label}</span>
					{#if col.cards.length > 0}
						<span
							class="col-count"
							aria-label={m.crew_workspace_board_column_task_count({ count: col.cards.length })}
						>
							{col.cards.length}
						</span>
					{/if}
				</div>

				<div
					class="col-cards"
					role="list"
					aria-label={m.crew_workspace_board_column_tasks({ label: col.label })}
				>
					{#if loading}
						<div class="col-skeleton" aria-busy="true">
							<Skeleton variant="rounded" height={74} />
							<Skeleton variant="rounded" height={74} />
						</div>
					{:else if col.cards.length === 0 && !strip && !nobody && !noTasks}
						<p class="col-empty" aria-live="polite">{m.common_state_empty()}</p>
					{/if}

					{#each col.cards as card (card.task.id)}
						<div animate:flip={{ duration: FLIP_MS }}>
							<BoardCard
								{card}
								column={col.id}
								{now}
								{lookup}
								entry={entryFor(crew.attention, card.hostKey, card.crewmate.id, card.task.id)}
								onopen={() => openCard(card)}
							/>
						</div>
					{/each}
				</div>
			</div>
		{/each}
	</div>
</div>

<style>
	/* Beside the traffic lights: the header pads the hidden list's width in, which left this button afloat. */
	.back {
		margin-left: calc(78px - var(--view-head-inset, 24px) - var(--crew-sidebar-w, 270px));
	}
	:global(html.opaque-window) .back {
		margin-left: calc(12px - var(--view-head-inset, 24px) - var(--crew-sidebar-w, 270px));
	}
	.board-wrap {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		background: var(--ca-surface-base);
	}
	.board-banner {
		flex: none;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 4px 12px;
		font-size: 12.5px;
		color: var(--ca-semantic-warning);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.board-banner .why {
		color: var(--ca-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
		flex: 1;
	}
	.col-skeleton {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.board-empty--big {
		padding: 28px 8px;
		font-size: 14px;
		flex-direction: column;
	}
	.board {
		display: flex;
		flex: 1;
		min-height: 0;
		gap: 0;
		overflow: hidden;
	}

	/* ─── Global empty state ──────────────────────────────────── */
	.board-empty {
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 8px;
		font-size: 12px;
		color: var(--ca-text-disabled);
		gap: 6px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}

	.mark {
		width: 56px;
	}
	.empty-clear {
		font-size: 12px;
		color: var(--ca-accent, var(--ca-text-secondary));
		background: none;
		border: none;
		padding: 0;
		cursor: default;
		text-decoration: underline;
	}

	/* ─── Column ──────────────────────────────────────────────── */
	.column {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		border-right: 0.5px solid var(--ca-outline-subtle);
	}

	.column.strip {
		flex: 0 0 40px;
	}
	.strip .col-header {
		justify-content: center;
		padding-inline: 0;
		border-bottom: none;
	}
	.strip .col-label {
		writing-mode: vertical-rl;
		white-space: nowrap;
	}
	.column:last-child {
		border-right: none;
	}

	.col-header {
		flex: none;
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 14px 12px 8px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}

	.col-label {
		font-size: 11.5px;
		font-weight: 600;
		letter-spacing: 0.05em;
		text-transform: uppercase;
		color: var(--ca-text-secondary);
	}

	.col-count {
		font-size: 11px;
		font-weight: 600;
		min-width: 18px;
		height: 18px;
		border-radius: 9px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 0 4px;
	}

	/* Needs you column: accent the count in the cards' own colour; error is for what failed. */
	.column[data-col="needs_you"] .col-count {
		background: color-mix(in oklab, var(--ca-semantic-warning) 15%, transparent);
		color: var(--ca-semantic-warning);
	}

	.col-cards {
		flex: 1;
		overflow-y: auto;
		padding: 8px;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.col-empty {
		font-size: 12px;
		color: var(--ca-text-disabled);
		text-align: center;
		padding: 24px 8px;
		margin: 0;
	}
</style>
