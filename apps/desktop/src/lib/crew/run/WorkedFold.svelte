<!--
	"Worked for 4m · 23 steps": once a task settles, what the crewmate did folds under one line and the result leads. The line
	opens the same list it was while the task ran (rows, answered approvals, sections of steps for an older server).
-->
<script lang="ts">
	import { ChevronRight } from "@lucide/svelte";
	import type { CrewmateStep } from "#lib/crew.ts";
	import { fmtElapsed } from "#lib/crew/chat/taskView.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import TaskTools from "./TaskTools.svelte";

	let {
		taskId,
		steps,
		title,
		durationMs,
		now,
		keepText = false,
	}: {
		taskId: string;
		steps: CrewmateStep[];
		title?: string;
		/** How long the task worked (ms), when known. */
		durationMs?: number;
		now?: number;
		/** The messages it wrote stay in the list: a task that was stopped or failed has no reply that says them. */
		keepText?: boolean;
	} = $props();

	let open = $state(false);
	const run = $derived(crew.runs[taskId]);
	const count = $derived(run && run.rows.length > 0 ? run.rows.length : steps.length);
	const summary = $derived(
		durationMs && durationMs >= 1000
			? m.crew_live_worked({ time: fmtElapsed(durationMs), count })
			: m.crew_live_worked_steps({ count }),
	);
</script>

{#if count > 0}
	<div class="worked">
		<button class="head" aria-expanded={open} onclick={() => (open = !open)}>
			<ChevronRight size={12} class={open ? "chev turned" : "chev"} aria-hidden="true" />
			<span>{summary}</span>
		</button>
		{#if open}
			<TaskTools {taskId} {steps} {title} running={false} {now} {keepText} />
		{/if}
	</div>
{/if}

<style>
	.worked {
		margin: 6px 0 2px;
	}
	.head {
		all: unset;
		display: inline-flex;
		align-items: center;
		gap: 4px;
		cursor: pointer;
		font-size: 12px;
		color: var(--ca-text-secondary);
		border-radius: 6px;
	}
	.head:hover {
		color: var(--ca-text-primary);
	}
	.head:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.head :global(.chev) {
		transition: transform 120ms;
	}
	.head :global(.chev.turned) {
		transform: rotate(90deg);
	}
</style>
