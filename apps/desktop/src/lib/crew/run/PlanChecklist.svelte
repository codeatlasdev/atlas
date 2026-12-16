<!--
	The agent's own checklist, pinned at the top of a running task's work: what it set out to do and how far it is
	("2 of 5"). The item it is on shimmers; done ones are dimmed and struck. The same list for every engine (hostd's
	`plan` run event). It leaves with the work when the task ends, so the result leads.
-->
<script lang="ts">
	import { Check, Circle } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { planView } from "./planView.ts";
	import type { PlanItem } from "#lib/crew/runEvents.ts";

	let { plan }: { plan: PlanItem[] | undefined } = $props();
	const view = $derived(planView(plan));
</script>

{#if view}
	<section class="plan" aria-label={m.crew_run_plan_title()}>
		<div class="count">{m.crew_run_plan_progress({ done: view.done, total: view.total })}</div>
		<ul>
			{#each view.items as item, i (i)}
				<li
					data-status={item.status}
					aria-current={i === view.current && item.status === "active" ? "step" : undefined}
				>
					<span class="icon" aria-hidden="true">
						{#if item.status === "done"}
							<Check size={11} />
						{:else}
							<Circle size={11} />
						{/if}
					</span>
					<span class="text" class:crew-shimmer={item.status === "active"}>{item.text}</span>
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	.plan {
		margin: 6px 0;
		padding: 6px 8px;
		border-radius: 8px;
		border: 1px solid var(--ca-border-default, transparent);
		font-size: 12.5px;
	}
	.count {
		font-size: 11.5px;
		font-variant-numeric: tabular-nums;
		margin-bottom: 2px;
		color: var(--ca-text-secondary);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	li {
		display: flex;
		align-items: baseline;
		gap: 8px;
		min-width: 0;
		color: var(--ca-text-primary);
	}
	.icon {
		flex: none;
		display: inline-grid;
		place-items: center;
		width: 14px;
		color: var(--ca-text-secondary);
	}
	.text {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	li[data-status="done"] {
		color: var(--ca-text-secondary);
	}
	li[data-status="done"] .icon {
		color: var(--ca-semantic-success);
	}
	li[data-status="done"] .text {
		text-decoration: line-through;
	}
	li[data-status="active"] .icon {
		color: var(--crew, var(--ca-brand-main));
	}
	li[data-status="pending"] {
		color: var(--ca-text-secondary);
	}
</style>
