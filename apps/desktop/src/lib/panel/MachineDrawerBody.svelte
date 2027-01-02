<script lang="ts">
	import { usePoll } from "#lib/clock.svelte.ts";
	import { errText } from "#lib/api.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { Button, Collapsible, EmptyState, toast } from "@codeatlasdev/ui";
	import Art from "#lib/art/Art.svelte";
	import { onMount } from "svelte";
	import DrawerRow from "./DrawerRow.svelte";
	import DrawerShell from "./DrawerShell.svelte";
	import PressureSection from "./PressureSection.svelte";
	import RunningSection from "./RunningSection.svelte";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { describe, human } from "./heavy.ts";
	import { bytes, cacheView, hygieneView, runTrend } from "./machine.ts";
	import { machine } from "./machine.svelte.ts";
	import { namesSomething, pastRuns } from "./owners.ts";
	import { m } from "#lib/i18n/m.ts";

	// Polled only while the drawer is open and the page visible; the report is a `ps` and a few small files.
	usePoll(
		3000,
		() => machine.open,
		() => {
			void machine.refresh();
			void machine.refreshWhy();
		},
	);

	let r = $derived(machine.report);
	let jobs = $derived(r ? [...r.heavy.running, ...r.heavy.queued] : []);
	// The same reading the verdict above was judged on.
	let why = $derived(machine.why);
	let runs = $derived(r ? pastRuns(r.history) : []);
	let hygiene = $derived(hygieneView(machine.hygiene));
	let cache = $derived(r ? cacheView(r.cache) : null);

	async function clearCache() {
		const ok = await confirmDialog(m.panel_machine_clear_cache_title(), {
			description: m.panel_machine_clear_cache_description(),
			confirmLabel: m.panel_machine_drawer_clear_cache(),
			destructive: true,
		});
		if (!ok) return;
		try {
			const freed = await machine.clearCache();
			toast.success(m.panel_machine_cache_cleared({ size: bytes(freed.bytes) }));
		} catch (e) {
			toast.error(errText(e));
		}
	}

	onMount(() => () => (machine.open = false));
</script>

<DrawerShell bind:open={machine.open} title={m.panel_machine_drawer_machine()} width="440px">
	{#if !r && !machine.why}
		<div class="empty">
			<EmptyState
				title={machine.failed ? m.panel_machine_report_unavailable() : m.panel_machine_reading()}
				description={machine.failed ? m.panel_machine_report_retry_hint() : ""}
			>
				<!-- No picture while reading: only the failure has one. -->
				{#snippet art()}
					{#if machine.failed}<Art scene="machine-unavailable" />{/if}
				{/snippet}
			</EmptyState>
		</div>
	{:else}
		<div class="body">
			<PressureSection>
				{#snippet kept()}<RunningSection />{/snippet}
			</PressureSection>

			{#if r}
				{#if why && why.load != null}
					{@const over = why.short === "load" || why.busy}
					<dl class="small">
						<div title={over ? m.panel_machine_past_heavy_gate() : undefined}>
							<dt>{m.panel_machine_processor()}</dt>
							<dd class:over>
								{m.panel_machine_load_cores({
									load: formatNumber(why.load, { minimumFractionDigits: 1, maximumFractionDigits: 1 }),
									cores: why.cores,
								})}
							</dd>
						</div>
					</dl>
				{/if}
				<div class="queue">
					<h3>{m.panel_machine_queue()}</h3>
					<p class="line">
						{jobs.length
							? m.panel_machine_queue_state({
									running: r.heavy.running.length,
									waiting: r.heavy.queued.length,
								})
							: m.panel_machine_queue_empty()}
					</p>
					{#if jobs.length}<p class="line">{m.panel_machine_queue_what()}</p>{/if}
				</div>
				{#each jobs as j (j.id)}
					{@const d = describe(j)}
					<DrawerRow
						tone={j.state === "running" ? "run" : "off"}
						pulse={j.state === "running"}
						disabled
						title={j.command}
					>
						<span class="title">{namesSomething(d.title) ? d.title : j.command}</span>
						<span class="detail">{d.detail}</span>
					</DrawerRow>
				{/each}

				<Collapsible variant="flush" divided title={m.panel_machine_more()}>
					{#if runs.length}
						<section aria-label={m.panel_machine_drawer_heavy_run_history()}>
							<h3>{m.panel_machine_drawer_heavy_run_history()}</h3>
							{#each runs as h (h.label)}
								{@const t = runTrend(h.secs)}
								<DrawerRow
									tone={t?.kind === "slower" ? "warn" : "off"}
									disabled
									title={h.secs.map(human).join(", ")}
								>
									<span class="title">{h.label}</span>
									<span class="detail">
										{m.panel_machine_history_stats({
											runs: m.panel_machine_runs({ count: h.secs.length }),
											avg: human(h.avg_s),
											max: human(h.max_s),
										})}{t && t.kind !== "steady"
											? ` · ${t.kind === "slower" ? m.panel_machine_trend_slower({ pct: t.pct }) : m.panel_machine_trend_faster({ pct: t.pct })}`
											: ""}
									</span>
									<span class="num mono">{human(h.last_s)}</span>
								</DrawerRow>
							{/each}
						</section>
					{/if}

					{#if cache}
						<section aria-label={m.panel_machine_drawer_task_cache()}>
							<h3>{m.panel_machine_drawer_task_cache()}</h3>
							<p class="line">
								{m.panel_machine_drawer_hit_rate({ rate: cache.rate })} · {cache.hits}
							</p>
							<p class="line">
								{m.panel_machine_drawer_time_saved({ saved: cache.saved })} · {m.panel_machine_drawer_saved_week(
									{ savedWeek: cache.savedWeek },
								)}
							</p>
							<p class="line" title={cache.full ? m.panel_machine_cache_nearly_full() : undefined}>
								{m.panel_machine_drawer_size()}: {cache.size}
							</p>
							{#each cache.projects as p (p.name)}
								<DrawerRow tone="off" disabled title={p.detail}>
									<span class="title">{p.name}</span>
									<span class="detail">{p.detail}</span>
									<span class="num mono">{p.saved}</span>
								</DrawerRow>
							{/each}
							<Button size="sm" variant="ghost" disabled={r.cache.entries === 0} onclick={clearCache}>
								{m.panel_machine_drawer_clear_cache()}
							</Button>
						</section>
					{/if}

					{#if hygiene.available}
						<section aria-label={m.panel_machine_drawer_orphans_and_disk()}>
							<h3>{m.panel_machine_drawer_orphans_and_disk()}</h3>
							<DrawerRow tone={hygiene.orphans ? "warn" : "ok"} disabled>
								<span class="title">{m.panel_machine_orphans({ count: hygiene.orphans })}</span>
								<span class="detail">
									{m.panel_machine_hygiene_detail({ live: hygiene.live, size: bytes(hygiene.freeable) })}
								</span>
							</DrawerRow>
							{#each hygiene.disk as d (d.name)}
								<DrawerRow tone="off" disabled>
									<span class="title">{d.name}</span>
									<span class="num mono">{bytes(d.bytes)}</span>
								</DrawerRow>
							{/each}
						</section>
					{/if}
				</Collapsible>
			{/if}
		</div>
	{/if}
</DrawerShell>

<style>
	.body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		margin: 0 -8px;
		padding: 0 8px 8px;
	}
	.small {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 24px;
		margin: 18px 6px 8px;
		font-size: 12px;
	}
	.small div {
		display: flex;
		gap: 6px;
	}
	dt,
	.line,
	.detail,
	.num {
		color: var(--ca-text-secondary);
	}
	dd {
		margin: 0;
		font-variant-numeric: tabular-nums;
	}
	.over {
		color: var(--ca-semantic-warning);
	}
	.queue {
		margin-top: 12px;
	}
	section {
		margin-bottom: 14px;
	}
	h3 {
		margin: 0;
		padding: 6px 6px 3px;
		font-size: 12.5px;
		font-weight: 600;
	}
	.line {
		margin: 0;
		padding: 2px 6px;
		font-size: 12px;
	}
	.title,
	.detail {
		flex: 0 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.detail,
	.num {
		font-size: 11px;
	}
	.num {
		margin-left: auto;
		flex: none;
	}
	.empty {
		flex: 1;
		display: grid;
		place-items: center;
	}
</style>
