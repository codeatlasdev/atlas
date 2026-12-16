<!-- One value report as lines: only the figures the report holds, then what it never claims. -->
<script lang="ts">
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { figures, partials, type ValueReport } from "#lib/crew/settings/digest.ts";

	let { report }: { report: ValueReport } = $props();

	const when = (s: number) => dateTime(s * 1000);
	const lines = $derived(figures(report));
	const notes = $derived(partials(report));
</script>

<div class="report">
	<p class="span">
		{m.crew_digest_window({ from: when(report.window.from), until: when(report.window.until) })}
	</p>
	{#if report.window.capped}<p class="note">{m.crew_digest_capped()}</p>{/if}
	<ul>
		{#each lines as f (f.id)}
			<li data-figure={f.id}>
				{#if f.id === "counts"}
					{m.crew_digest_figure_counts({
						done: f.v.done,
						quiet: f.v.quiet,
						failed: f.v.failed,
						needs: f.v.needs,
					})}
				{:else if f.id === "cancelled"}
					{m.crew_digest_figure_cancelled({ n: f.v.n })}
				{:else if f.id === "failed"}
					{m.crew_digest_figure_failed({ n: f.v.n })}
				{:else if f.id === "needs"}
					{m.crew_digest_figure_needs({ n: f.v.n, age: f.v.age })}
				{:else if f.id === "prs"}
					{m.crew_digest_figure_prs({
						n: f.v.n,
						merged: f.v.merged,
						closed: f.v.closed,
						open: f.v.open,
						unknown: f.v.unknown,
					})}
				{:else if f.id === "gate"}
					{m.crew_digest_figure_gate({ passed: f.v.passed, failed: f.v.failed, not_run: f.v.not_run })}
				{:else if f.id === "approvals"}
					{m.crew_digest_figure_approvals({
						person: f.v.person,
						policy: f.v.policy,
						system: f.v.system,
						expired: f.v.expired,
					})}
				{:else if f.id === "tokens"}
					{m.crew_digest_figure_tokens({ tokens: f.v.tokens })}
				{:else if f.id === "cost"}
					{m.crew_digest_figure_cost({ usd: f.v.usd, usd_turns: f.v.usd_turns, turns: f.v.turns })}
				{:else if f.id === "elapsed"}
					{m.crew_digest_figure_elapsed({ elapsed: f.v.elapsed, n: f.v.n })}
				{:else if f.id === "waits"}
					{m.crew_digest_figure_waits({
						elapsed: f.v.elapsed,
						n: f.v.n,
						work: f.v.work,
						waited: f.v.waited,
						m: f.v.m,
					})}
				{:else if f.id === "skipped"}
					{m.crew_digest_figure_skipped({ skipped: f.v.skipped, dropped: f.v.dropped, stops: f.v.stops })}
				{/if}
			</li>
		{/each}
		{#each report.work?.prs_opened ?? [] as pr (pr.url)}
			<li class="pr"><a href={pr.url} target="_blank" rel="noreferrer">{pr.url}</a></li>
		{/each}
	</ul>
	{#each notes as n (n.source)}
		<p class="note">{m.crew_digest_partial({ source: n.source, date: when(n.from) })}</p>
	{/each}
	<p class="note">{m.crew_digest_not_measured()}</p>
</div>

<style>
	.report ul {
		margin: 4px 0;
		padding-left: 18px;
		font-size: 12px;
	}
	.span {
		margin: 0;
		font-size: 12px;
		font-weight: 600;
	}
	.note {
		margin: 4px 0 0;
		font-size: 11px;
		color: var(--ca-color-text-muted, currentColor);
	}
	.pr {
		list-style: none;
		margin-left: 12px;
	}
</style>
