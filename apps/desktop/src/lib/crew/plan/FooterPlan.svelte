<!--
	The plan meters of the sidebar's footer (#1267): one block per account that has a number, for every crew server that
	answers. A server that cannot say adds nothing here; its settings say why.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import PlanWindows from "./PlanWindows.svelte";
	import { plans } from "./plan.svelte.ts";
	import { loadPlan, planAccount } from "./plan.ts";

	const keys = $derived(
		crew.servers
			.filter((h) => h.key !== "" && crew.connOf(h) === "ok")
			.map((h) => h.key)
			.join("\n"),
	);
	$effect(() => {
		void crew.planRevision;
		const list = keys === "" ? [] : keys.split("\n");
		// A server older than the command, or one that went away, has no meters.
		untrack(() => list.forEach((k) => void loadPlan(k).catch(() => delete plans.by[k])));
	});

	const shown = $derived(
		(keys === "" ? [] : keys.split("\n")).flatMap((hostKey) =>
			(plans.by[hostKey] ?? []).filter((r) => r.windows.length > 0).map((reading) => ({ hostKey, reading })),
		),
	);
</script>

{#if shown.length > 0}
	<div class="plans">
		{#each shown as { hostKey, reading } (`${hostKey}/${reading.engine}/${reading.account}/${reading.crewmate ?? ""}`)}
			<button type="button" class="plan" onclick={() => crewNav.openSettings({ hostKey })}>
				<span class="who">{planAccount(reading)}</span>
				<PlanWindows {reading} compact />
			</button>
		{/each}
	</div>
{/if}

<style>
	.plans {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 132px;
		overflow-y: auto;
		margin-bottom: 4px;
	}
	.plan {
		display: flex;
		flex-direction: column;
		gap: 2px;
		width: 100%;
		padding: 4px 8px;
		text-align: left;
		background: none;
		border: 0;
		border-radius: 8px;
		cursor: pointer;
	}
	.plan:hover {
		background: var(--ca-outline-default);
	}
	.who {
		font-size: 11px;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
