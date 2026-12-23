<!-- The windows of one plan reading (#1267), each with the kit's meter; without one, why there is no number. -->
<script lang="ts">
	import { Progress } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { PLAN_HIGH } from "./plan.svelte.ts";
	import { type PlanReading, planAccount, reasonText, resetText, staleText, windowName } from "./plan.ts";

	let { reading, compact = false }: { reading: PlanReading; compact?: boolean } = $props();
</script>

{#if reading.windows.length === 0}
	<span class="note">
		{m.crew_accounts_plan_not_available()}{#if !compact && reasonText(reading)}: {reasonText(reading)}{/if}
	</span>
{:else}
	<ul class="windows" class:compact>
		{#each reading.windows as w (`${w.provider ?? ""}/${w.name}`)}
			<li>
				<span class="name">{windowName(w)}</span>
				<span class="meter" class:high={w.used_pct >= PLAN_HIGH}>
					<Progress
						size="sm"
						value={Math.min(w.used_pct, 100)}
						label={m.crew_accounts_plan_meter({
							account: planAccount(reading),
							window: windowName(w),
							pct: w.used_pct,
						})}
						title={resetText(w)}
					/>
				</span>
				<span class="pct">{m.crew_accounts_plan_pct({ pct: w.used_pct })}</span>
				{#if !compact && resetText(w)}<span class="note reset">{resetText(w)}</span>{/if}
			</li>
		{/each}
	</ul>
	{#if staleText(reading)}
		<span class="note">
			{staleText(reading)}{#if !compact && reasonText(reading)}. {reasonText(reading)}{/if}
		</span>
	{/if}
{/if}

<style>
	.windows {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin: 0;
		padding: 0;
		list-style: none;
		width: 100%;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.name {
		min-width: 9ch;
	}
	.meter {
		flex: 1 1 60px;
		max-width: 220px;
	}
	.meter.high {
		--ca-progress-bar: var(--ca-semantic-warning);
	}
	.pct {
		color: var(--ca-text-primary);
		font-variant-numeric: tabular-nums;
	}
	.note {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.compact li {
		font-size: 11px;
	}
</style>
