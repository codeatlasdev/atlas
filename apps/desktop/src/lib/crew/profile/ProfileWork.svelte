<!-- What the crewmate has been doing: its last tasks (each opens the chat at that task) and its week in numbers. -->
<script lang="ts">
	import { Skeleton } from "@codeatlasdev/ui";
	import type { Crewmate } from "#lib/crew.ts";
	import UsageSparkline from "#lib/crew/UsageSparkline.svelte";
	import { fmtElapsed } from "#lib/crew/chat/taskView.ts";
	import { chipOf, promptLine, recentTasks, weekStats, type ResultChip } from "#lib/crew/profile/week.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import { fmtTokens } from "#lib/crew/settings/usage.ts";
	import { formatNumber, relativeTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		crewmate,
		settings,
		onopen,
	}: { crewmate: Crewmate; settings: CrewmateSettings; onopen: (taskId: string) => void } = $props();

	let now = $state(Date.now());
	const tasks = $derived(crew.tasks);
	const recent = $derived(recentTasks(tasks));
	const week = $derived(weekStats(tasks, now));
	// The tasks the store holds are the open crewmate's (the profile selects it): never show another's.
	const mine = $derived(crew.selected?.crewmateId === crewmate.id);

	$effect(() => {
		void tasks;
		now = Date.now();
	});

	const chipLabel = (c: ResultChip) =>
		({
			done: m.crew_workspace_board_column_done(),
			failed: m.crew_chat_task_message_failed(),
			cancelled: m.crew_chat_task_message_cancelled(),
			running: m.crew_chat_header_working(),
			queued: m.crew_workspace_board_queued(),
			waiting: m.crew_chat_header_needs_you(),
		})[c];
</script>

<section class="block" aria-labelledby="profile-recent">
	<h2 id="profile-recent">{m.crew_profile_section_recent()}</h2>
	{#if mine && recent.length > 0}
		<ul class="tasks">
			{#each recent as t (t.id)}
				{@const chip = chipOf(t.state)}
				<li>
					<button class="task" onclick={() => onopen(t.id)}>
						<span class="task-text">{promptLine(t.prompt) || "…"}</span>
						{#if chip}<span class="chip" data-chip={chip}>{chipLabel(chip)}</span>{/if}
						<span class="task-when">{relativeTime(t.ts, now)}</span>
					</button>
				</li>
			{/each}
		</ul>
	{:else}
		{#if crew.tasksLoading}
			<div class="sk" role="status" aria-label={m.common_state_loading()}>
				{#each [0, 1, 2] as i (i)}<Skeleton variant="rounded" height={34} />{/each}
			</div>
		{:else}
			<p class="muted">{m.crew_profile_recent_empty()}</p>
		{/if}
	{/if}
</section>

<section class="block" aria-labelledby="profile-week">
	<h2 id="profile-week">{m.crew_profile_section_week()}</h2>
	<div class="tiles">
		<div class="tile">
			<span class="tile-n">{mine ? formatNumber(week.done) : "–"}</span>
			<span class="tile-l">{m.crew_profile_week_tasks()}</span>
		</div>
		<div class="tile">
			<span class="tile-n">{mine && week.workedMs > 0 ? fmtElapsed(week.workedMs) : "–"}</span>
			<span class="tile-l">{m.crew_profile_week_time()}</span>
		</div>
		<div class="tile">
			<span class="tile-n">
				{settings.usageLoading || settings.usageError ? "–" : fmtTokens(settings.usageTotals.week)}
			</span>
			<span class="tile-l">{m.crew_profile_week_tokens()}</span>
		</div>
		<div class="tile">
			<span class="tile-n">
				{settings.usageLoading || settings.usageError || settings.usageWeekCost <= 0
					? "–"
					: formatNumber(settings.usageWeekCost, { style: "currency", currency: "USD" })}
			</span>
			<span class="tile-l">{m.crew_profile_week_cost()}</span>
		</div>
	</div>
	{#if !settings.usageLoading && !settings.usageError}<UsageSparkline data={settings.usageData} />{/if}
</section>

<style>
	.sk {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.block {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h2 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.muted {
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.tasks {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	.task {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 8px 10px;
		border: none;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.task:hover {
		background: var(--ca-vibrancy-fill);
	}
	.task:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: -2px;
	}
	.task-text {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.task-when {
		flex: none;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.chip {
		flex: none;
		font-size: 11px;
		padding: 1px 8px;
		border-radius: 999px;
		color: var(--ca-text-secondary);
		background: var(--ca-vibrancy-fill);
	}
	.chip[data-chip="done"] {
		color: var(--ca-semantic-success, #22c55e);
	}
	.chip[data-chip="failed"] {
		color: var(--ca-semantic-error, #ef4444);
	}
	.chip[data-chip="waiting"] {
		color: var(--ca-semantic-warning, #e67700);
	}
	.tiles {
		display: grid;
		grid-template-columns: repeat(4, minmax(0, 1fr));
		gap: 8px;
	}
	.tile {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 10px 12px;
		border-radius: 10px;
		background: color-mix(in oklab, var(--ca-text-primary) 3%, transparent);
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.tile-n {
		font-size: 18px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.tile-l {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
