<script lang="ts">
	import { useNow } from "#lib/clock.svelte.ts";
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { Button, EmptyState, Spinner } from "@codeatlasdev/ui";
	import { ChevronRight } from "@lucide/svelte";
	import { api, type ProjectView } from "#lib/api.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { themes } from "#lib/stores/theme.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import Charts from "./Charts.svelte";
	import ConfigProblem from "./ConfigProblem.svelte";
	import PanelStatus from "./PanelStatus.svelte";
	import PanelHeader from "./PanelHeader.svelte";
	import PanelKpis from "./PanelKpis.svelte";
	import ServiceGrid from "./ServiceGrid.svelte";
	import Art from "#lib/art/Art.svelte";
	import SetupRow from "#lib/components/SetupRow.svelte";
	import StateTimeline from "./StateTimeline.svelte";
	import { hex } from "./color.ts";
	import { metrics } from "./metrics.svelte.ts";
	import { activity } from "./activity.svelte.ts";
	import { provideLiveRev } from "./liveRev.svelte.ts";
	import { windowFocus } from "#lib/stores/windowFocus.svelte.ts";
	import { confirmRestart } from "./confirmRestart.ts";
	import { chooseDetails, detailsChoice } from "./detailsChoice.svelte.ts";
	import { emptyPanel, explainingLines, lastLines, serviceRows, verdict } from "./overview.ts";
	import { isGreen } from "./serviceState.ts";
	import { m } from "#lib/i18n/m.ts";

	/** `visible`: this panel's tab is the one on screen (a mounted tab behind another keeps its component alive). */
	let { project, visible = true }: { project: ProjectView; visible?: boolean } = $props();
	// The charts, sparklines and timeline redraw on this revision, which stands still while nobody can see them.
	const revision = provideLiveRev(() => visible && windowFocus.focused);

	let live = $derived(store.live[project.id]);
	let cfg = $derived(store.configs[project.id]);
	let root = $state<HTMLElement | null>(null);
	const clk = useNow(15_000);

	let services = $derived(serviceRows(cfg?.services ?? [], live?.services, project.running));
	// The names as one string first: the runner re-sends every row every few seconds (a new `services` array with the same
	// names), and an array of names that is new each time rebuilt the charts' series and the timeline's lanes for nothing
	// (a canvas redraw per chart, ~6 ms of the web process per event, docs/perf/linux-webkit-study.md). A string compares by value.
	let nameKey = $derived(services.map((s) => s.name).join("\0"));
	let names = $derived(nameKey ? nameKey.split("\0") : []);
	// ── KPIs: recomputed once per published metrics revision (≤1/s) ──
	let kpi = $derived.by(() => {
		void revision.rev;
		const t = metrics.totals(project.id);
		return {
			mem: t.mem,
			cpu: t.cpu,
			restarts: metrics.restartsLastHour(project.id, clk.now),
			errors: metrics.errorsLast(project.id, 5 * 60_000),
		};
	});
	let status = $derived(verdict(services, project.running));

	// Last log line per service, read once per log revision (the ring is append-only).
	let tickers = $derived.by(() => {
		void live?.logRev;
		return lastLines(store.logs(project.id).items, names);
	});
	let reasons = $derived.by(() => {
		void live?.logRev;
		return explainingLines(
			store.logs(project.id).items,
			status.problems.map((s) => s.name),
		);
	});

	// Segments mutate in place (no reactivity inside the history): copy per revision so the
	// timeline sees new objects, and use the sample time as its right edge so bands advance.
	let timelineData = $derived.by(() => {
		void revision.rev;
		return {
			end: metrics.sampledAt(project.id),
			lanes: names.map((name) => ({
				name,
				segments: metrics.service(project.id, name).segments.map((s) => ({ ...s })),
			})),
		};
	});
	let bands = $derived(timelineData.lanes.some((l) => l.segments.some((s) => s.band !== "stopped")));

	// Canvas-safe colors for the sparklines, resolved once per theme/space.
	let colors = $derived.by(() => {
		const key = `${themes.current?.name}:${project.id}`;
		const scope = root ?? document.body;
		return {
			cpu: hex("var(--space-accent, var(--ca-brand-main))", key, scope),
			mem: hex("var(--ca-semantic-info)", key, scope),
		};
	});

	const space = useSpace();

	function showLogs(name: string) {
		store.focusedService = name;
		activity.seek = { project: project.id, service: name };
		const w = space.worktree;
		if (w) ws.reveal(w.id, (t) => t.kind === "logs", { kind: "logs", label: m.shell_commands_logs() });
	}

	function openConfig() {
		const w = space.worktree;
		if (w) ws.reveal(w.id, (t) => t.kind === "config", { kind: "config", label: m.shell_commands_config() });
	}

	// Live rows (a running stack) keep the grid even before the config has loaded.
	let apps = $derived((cfg?.services ?? []).filter((s) => s.target?.how === "browser"));
	let empty = $derived(
		services.length
			? ({ kind: "services" } as const)
			: emptyPanel(project, cfg, !!store.configFailed[project.id]),
	);
	let stackBusy = $derived(!!store.busy[`stack:${project.id}`]);
	// `upSince` is a plain field: the revision is what says a sample may have set or cleared it.
	let uptime = $derived.by(() => {
		void revision.rev;
		const since = metrics.upSince(project.id);
		return since && project.running ? Math.max(0, clk.now - since) : null;
	});

	/** With room for both charts under the services, "Details" starts open: side by side from 700 px of content
	 * (the two 340 px columns of `.cols2` and its gap), else one above the other. */
	const BESIDE_PX = 300;
	const STACKED_PX = 560;
	let detailsEl = $state<HTMLElement | null>(null);
	let roomy = $state(false);
	// What is above "Details" changes with these (opening it moves only what is below). A string compares by value: the
	// rows the runner re-sends every few seconds force no new layout read.
	let aboveKey = $derived(`${services.length}:${status.kind}:${status.problems.length}`);
	$effect(() => {
		const el = detailsEl;
		const box = root;
		if (!el || !box) return;
		void aboveKey;
		const measure = () => {
			const above = el.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
			const beside = box.clientWidth - 40 >= 700;
			roomy = box.clientHeight - above >= (beside ? BESIDE_PX : STACKED_PX);
		};
		measure();
		const ro = new ResizeObserver(measure);
		ro.observe(box);
		return () => ro.disconnect();
	});
	// The person's own choice wins. Without one: open when nothing needs them and it costs no scrolling; nothing of it
	// is drawn while closed.
	let details = $derived(
		detailsChoice.value
			? detailsChoice.value === "open"
			: roomy && bands && (status.kind === "up" || status.kind === "partial"),
	);

	const start = (profiles?: string[]) =>
		store.run(`stack:${project.id}`, () => api.start(project.id, profiles));

	async function restart(name: string) {
		// A hung or degraded service still has a process to interrupt; a failed one does not.
		const alive = status.problems.some((s) => s.name === name && s.state !== "failed");
		if (alive && !(await confirmRestart(name))) return;
		void store.run(`svc:${project.id}:${name}`, () => api.service(project.id, "restart_service", name));
	}
</script>

<div class="scroll" bind:this={root}>
	<PanelHeader {project} {live} />

	{#if project.error}
		<ConfigProblem {project} />
	{/if}

	{#if empty.kind === "detected" || empty.kind === "nothing"}
		<div class="hero">
			<EmptyState
				title={m.panel_no_services_yet()}
				description={empty.kind === "detected"
					? m.panel_atlas_recognized_this_folder_but()
					: m.panel_atlas_did_not_recognize_a()}
			>
				{#snippet art()}<Art scene={empty.kind === "detected" ? "no-services" : "unknown-folder"} />{/snippet}
				{#snippet actions()}
					<Button variant="glass" onclick={openConfig}>{m.panel_set_up_services()}</Button>
				{/snippet}
			</EmptyState>
		</div>
	{:else if empty.kind === "empty-file"}
		<div class="hero">
			<EmptyState title={m.panel_no_services_yet()} description={m.panel_the_atlas_yaml_in_this()}>
				{#snippet art()}<Art scene="empty-config" />{/snippet}
				{#snippet actions()}
					<Button variant="glass" onclick={openConfig}>{m.panel_edit_atlas_yaml()}</Button>
				{/snippet}
			</EmptyState>
		</div>
	{:else if empty.kind === "loading"}
		<div class="hero"><Spinner size={16} /></div>
	{:else if empty.kind === "broken"}
		<!-- The block above is the message. The scene gets what height is left, and only if that is enough for it. -->
		<div class="room">
			<div class="fit"><Art scene="config-broken" size="lg" /></div>
		</div>
	{:else if empty.kind === "services"}
		<!-- A broken file cannot start anything: its own block above is the whole story while stopped. -->
		{#if project.running || !project.error}
			<PanelStatus
				verdict={status}
				{services}
				{apps}
				lines={reasons}
				{uptime}
				restarts={kpi.restarts}
				errors={kpi.errors}
				busy={stackBusy}
				disabled={!!project.error}
				profiles={project.profiles}
				onstart={start}
				onlogs={showLogs}
				onrestart={restart}
			/>
		{/if}

		<section>
			<h3>{m.panel_kpis_services()} <span class="n">{services.length}</span></h3>
			<ServiceGrid
				projectId={project.id}
				{services}
				running={project.running}
				{tickers}
				{colors}
				onlogs={showLogs}
			/>
		</section>

		<section class="details" bind:this={detailsEl}>
			<button class="disclose" aria-expanded={details} onclick={() => chooseDetails(!details)}>
				<ChevronRight size={14} />
				{m.common_details()}
			</button>
			{#if details}
				{#if project.running && bands}
					<div class="cols2">
						<section>
							<h3>{m.panel_resources()}</h3>
							<div class="box"><Charts projectId={project.id} {names} /></div>
						</section>
						<section>
							<h3>{m.panel_health_over_time()}</h3>
							<div class="box">
								<StateTimeline lanes={timelineData.lanes} end={timelineData.end} onpick={showLogs} />
							</div>
						</section>
					</div>
				{/if}
				<PanelKpis
					{project}
					{cfg}
					{live}
					running={project.running}
					restarts={kpi.restarts}
					errors={kpi.errors}
					mem={kpi.mem}
					cpu={kpi.cpu}
				/>
			{/if}
		</section>
	{/if}

	{#if cfg?.setup?.command}
		<!-- Quiet at the bottom when fine; SetupRow says when it is running or failed, and then it comes first. -->
		<div class="setup"><SetupRow id={project.id} setup={cfg.setup} /></div>
	{/if}
</div>

<style>
	.scroll {
		flex: 1;
		min-width: 0;
		overflow-y: auto;
		padding: 16px 20px 32px;
		display: flex;
		flex-direction: column;
		gap: 20px;
	}
	h3 {
		display: flex;
		align-items: baseline;
		gap: 6px;
		font-size: 13px;
		font-weight: 650;
		margin: 0 0 8px;
	}
	.n {
		font-size: 12px;
		font-weight: 500;
		color: var(--ca-text-secondary);
	}
	.hero {
		flex: 1;
		display: grid;
		place-items: center;
		min-height: 260px;
	}
	/* Basis 0, so it never pushes the block or the Setup line; the margin takes back the gap it would add. */
	.room {
		flex: 1 1 0;
		min-height: 0;
		margin-top: -20px;
		overflow: hidden;
		container-type: size;
	}
	.fit {
		display: none;
		max-width: 296px;
		margin: 20px auto 0;
	}
	@container (min-height: 220px) {
		.fit {
			display: block;
		}
	}
	.disclose {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 4px 6px 4px 0;
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 13px;
		font-weight: 600;
	}
	.disclose[aria-expanded="true"] :global(svg) {
		rotate: 90deg;
	}
	.details {
		display: flex;
		flex-direction: column;
		align-items: stretch;
		gap: 12px;
	}
	.details > .disclose {
		align-self: flex-start;
	}
	/* A setup that is running or failed needs you: it moves up, right under the name. */
	.scroll > :global(.title),
	.scroll > :global(.strip) {
		order: -2;
	}
	.setup:has(:global([data-setup="running"])),
	.setup:has(:global([data-setup="failed"])) {
		order: -1;
	}
	.cols2 {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(340px, 1fr));
		gap: 20px;
		align-items: start;
	}
	.box {
		border-radius: 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised);
		padding: 12px 14px;
		min-width: 0;
	}
</style>
