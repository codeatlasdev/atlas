<!--
	What a crewmate did and said for a task, in the order it happened: its tool rows, the answers to the calls held for a
	person, and every message it wrote (the open one growing under a caret), from the run events and the streamed reply
	(`crew_run`, `crew_text`). A server without run events gives the sections of steps instead (`TaskWork`).
-->
<script lang="ts">
	import type { CrewmateStep } from "#lib/crew.ts";
	import TaskWork from "#lib/crew/TaskWork.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import ApprovalRow from "./ApprovalRow.svelte";
	import StreamMarkdown from "./StreamMarkdown.svelte";
	import PlanChecklist from "./PlanChecklist.svelte";
	import ToolRows from "./ToolRows.svelte";
	import { buildTimeline } from "./timeline.ts";

	let {
		taskId,
		steps,
		title,
		running,
		now,
		keepText = false,
	}: {
		taskId: string;
		steps: CrewmateStep[];
		title?: string;
		running: boolean;
		now?: number;
		/** Settled, and still show what it wrote (a task with no reply of its own: stopped or failed). */
		keepText?: boolean;
	} = $props();

	const items = $derived(buildTimeline(crew.runs[taskId], crew.texts[taskId], !running));
	/** Messages are the reply as it is written: once the task settled, the task's own reply is the one shown, unless it has none. */
	const keyOf = (item: (typeof items)[number], i: number) =>
		item.kind === "text"
			? "m:" + item.id
			: item.kind === "tools"
				? `t:${item.rows[0].callId}:${item.rows[0].seq ?? i}`
				: `a:${item.entry.req}:${item.entry.seq}`;
	const shown = $derived(running || keepText ? items : items.filter((i) => i.kind !== "text"));
</script>

{#if running}
	<!-- The agent's own checklist leads its work while it runs; once the task ends it folds away with the work. -->
	<PlanChecklist plan={crew.runs[taskId]?.plan} />
{/if}
{#if shown.length > 0}
	{#each shown as item, i (keyOf(item, i))}
		{#if item.kind === "text"}
			<div class="msg-text"><StreamMarkdown text={item.text} open={item.open} /></div>
		{:else if item.kind === "tools"}
			<ToolRows rows={item.rows} {now} />
		{:else}
			<ApprovalRow
				tool={item.entry.tool}
				decision={item.entry.decision ?? ""}
				source={item.entry.source ?? ""}
				at={item.entry.resolvedAt ?? 0}
				by={crew.settledBy[item.entry.req]?.by}
				device={crew.settledBy[item.entry.req]?.device}
			/>
		{/if}
	{/each}
{:else}
	<TaskWork {steps} {title} {running} />
{/if}

<style>
	.msg-text {
		margin: 6px 0;
	}
</style>
