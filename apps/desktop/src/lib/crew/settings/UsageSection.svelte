<!-- Usage: token sparkline plus today / 7d / 30d totals. -->
<script lang="ts">
	import { Skeleton } from "@codeatlasdev/ui";
	import UsageSparkline from "#lib/crew/UsageSparkline.svelte";
	import BudgetRows from "#lib/crew/settings/BudgetRows.svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import { fmtTokens } from "#lib/crew/settings/usage.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, settings }: { crewmate: Crewmate; settings: CrewmateSettings } = $props();
</script>

<BudgetRows {crewmate} />
{#if settings.usageLoading}
	<!-- The sparkline and the three totals, as skeletons of their own size. -->
	<div class="usage-loading" aria-busy="true" aria-label={m.common_state_loading()}>
		<Skeleton variant="rounded" height={48} />
		<div class="usage-totals">
			<Skeleton variant="rounded" width={90} height={14} />
			<Skeleton variant="rounded" width={90} height={14} />
			<Skeleton variant="rounded" width={90} height={14} />
		</div>
	</div>
{:else if settings.usageError}
	<p class="usage-stat" role="alert">
		{m.crew_settings_usage_could_not_read({ error: settings.usageError })}
	</p>
{:else}
	<UsageSparkline data={settings.usageData} />
	<div class="usage-totals">
		<span class="usage-stat">
			{m.crew_settings_usage_section_today({ tokens: fmtTokens(settings.usageTotals.today) })}
		</span>
		<span class="usage-stat">
			{m.crew_settings_usage_section_7d({ tokens: fmtTokens(settings.usageTotals.week) })}
		</span>
		<span class="usage-stat">
			{m.crew_settings_usage_section_30d({ tokens: fmtTokens(settings.usageTotals.month) })}
		</span>
	</div>
{/if}

<style>
	.usage-loading {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.usage-totals {
		display: flex;
		gap: 12px;
		padding: 4px 0;
	}
	.usage-stat {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
