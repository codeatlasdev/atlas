<script lang="ts">
	import { Cpu, MemoryStick, RotateCw, TriangleAlert } from "@lucide/svelte";
	import { api, type ProjectConfig, type ProjectView } from "#lib/api.ts";
	import { fmtMem, tilde } from "#lib/format.ts";
	import { revealLabel } from "#lib/keys.ts";
	import { store, type Live } from "#lib/stores/projects.svelte.ts";
	import Kpi from "./Kpi.svelte";
	import { hasNamedUrls } from "./namedUrls.ts";
	import { portsLabel } from "./overview.ts";
	import { m } from "#lib/i18n/m.ts";

	/** The panel's "Details": the numbers, then where the project lives (branch, ports, runner, folder). */
	let {
		project,
		cfg,
		live,
		running,
		restarts,
		errors,
		mem,
		cpu,
	}: {
		project: ProjectView;
		cfg: ProjectConfig | undefined;
		live: Live | undefined;
		running: boolean;
		restarts: number;
		errors: number;
		mem: number;
		cpu: number;
	} = $props();

	let ports = $derived(portsLabel(cfg?.services ?? []));
	/** Named URLs make the port shift invisible to the user: it only explains ports. */
	let shifted = $derived(
		project.port_offset && !(!project.host && hasNamedUrls(live?.services, cfg?.services)),
	);
</script>

<div class="kpis">
	<Kpi
		icon={MemoryStick}
		label={m.panel_kpis_memory()}
		value={running ? fmtMem(Math.round(mem)) : "—"}
		hint={m.panel_kpis_hint_all_services()}
		tone="off"
	/>
	<Kpi
		icon={Cpu}
		label={m.panel_kpis_cpu()}
		value={running ? `${Math.round(cpu)}%` : "—"}
		hint={m.panel_kpis_hint_of_one_core()}
		tone="off"
	/>
	<Kpi
		icon={RotateCw}
		label={m.panel_kpis_restarts()}
		value={String(restarts)}
		hint={m.panel_kpis_hint_last_hour()}
		tone={restarts ? "warn" : "off"}
	/>
	<Kpi
		icon={TriangleAlert}
		label={m.panel_kpis_errors()}
		value={String(errors)}
		hint={m.panel_kpis_hint_last_5_min()}
		tone={errors ? "fail" : "off"}
	/>
</div>

<dl class="facts">
	{#if project.branch}
		<dt>{m.panel_facts_branch()}</dt>
		<dd class="mono">
			{project.branch}{shifted ? ` · ${m.panel_header_ports_offset({ offset: project.port_offset })}` : ""}
		</dd>
	{/if}
	{#if ports}
		<dt>{m.panel_facts_ports()}</dt>
		<dd class="mono" title={m.panel_header_ports_of_the_services()}>{ports}</dd>
	{/if}
	{#if running && live?.mode}
		<dt>{m.panel_facts_version()}</dt>
		<dd>{live.mode}{live.version ? ` · v${live.version}` : ""}</dd>
	{/if}
	<dt>{m.panel_facts_folder()}</dt>
	<dd>
		<button
			class="root mono"
			title={revealLabel()}
			onclick={() => store.run("reveal", () => api.reveal(project.id))}
		>
			{tilde(project.root)}
		</button>
	</dd>
</dl>

<style>
	.kpis {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
		gap: 10px;
	}
	.facts {
		display: grid;
		grid-template-columns: auto 1fr;
		gap: 4px 16px;
		margin: 0;
		font-size: 12px;
	}
	dt {
		color: var(--ca-text-secondary);
	}
	dd {
		margin: 0;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.root {
		border: 0;
		padding: 0;
		background: transparent;
		color: inherit;
		font-size: inherit;
		text-align: left;
		text-decoration: underline;
		text-underline-offset: 2px;
		overflow-wrap: anywhere;
	}
</style>
