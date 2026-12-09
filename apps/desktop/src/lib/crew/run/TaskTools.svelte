<!--
	What a crewmate did for a task, before its reply: the tool rows with their status when the crew server sends run
	events (`crew_run`), else the sections of steps an older server gives (`TaskWork`).
-->
<script lang="ts">
	import type { CrewmateStep } from "#lib/crew.ts";
	import { toolRows } from "#lib/crew/runEvents.ts";
	import TaskWork from "#lib/crew/TaskWork.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import ToolRows from "./ToolRows.svelte";

	let {
		taskId,
		steps,
		title,
		running,
	}: { taskId: string; steps: CrewmateStep[]; title?: string; running: boolean } = $props();

	const rows = $derived(toolRows(crew.runs[taskId]));
</script>

{#if rows.length > 0}
	<ToolRows {rows} />
{:else}
	<TaskWork {steps} {title} {running} />
{/if}
