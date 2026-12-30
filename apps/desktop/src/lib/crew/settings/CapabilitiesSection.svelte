<!-- Tools: what this crewmate can use. hostd's own tools as switches (the core ones locked on), then the external MCP
     servers the owner registered. A switch writes the crewmate's own grants; what a wider scope refuses stays off here
     and says whose grants did it. hostd enforces it: a switched-off tool is refused at its route. -->
<script lang="ts">
	import { Switch, toast } from "@codeatlasdev/ui";
	import type { Crewmate } from "#lib/crew.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { CapabilitiesState } from "#lib/crew/capabilities.svelte.ts";
	import { serverNotice, toolsByGroup, type Scope, type ServerView } from "#lib/crew/capabilities.ts";
	import LoadError from "#lib/crew/LoadError.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	// One state per crewmate and server; a new one when either changes.
	const caps = $derived(new CapabilitiesState(hostKey, crewmate.id));
	const eff = $derived(caps.list?.effective);

	$effect(() => {
		// Read when opened, and again when hostd says the registry changed.
		void crew.capabilitiesRev;
		void caps.load();
	});

	async function flip(run: () => Promise<boolean>) {
		if (!(await run())) toast.error(caps.error);
	}

	const groupLabel = (g: string): string => {
		switch (g) {
			case "approval":
				return m.crew_capabilities_group_approval();
			case "ask":
				return m.crew_capabilities_group_ask();
			case "capabilities":
				return m.crew_capabilities_group_capabilities();
			case "profile":
				return m.crew_capabilities_group_profile();
			case "ui":
				return m.crew_capabilities_group_ui();
			case "delegation":
				return m.crew_capabilities_group_delegation();
			case "agents":
				return m.crew_capabilities_group_agents();
			case "project":
				return m.crew_capabilities_group_project();
			case "gate":
				return m.crew_capabilities_group_gate();
			default:
				return g;
		}
	};

	const refusedBy = (scope: Scope | undefined): string => {
		switch (scope) {
			case "crew":
				return m.crew_capabilities_refused_crew();
			case "project":
				return m.crew_capabilities_refused_project();
			case "team":
				return m.crew_capabilities_refused_team();
			default:
				return m.crew_capabilities_refused_crewmate();
		}
	};

	const notice = (s: ServerView, engine: string): string => {
		switch (serverNotice(s)) {
			case "not_granted":
				return m.crew_capabilities_notice_not_granted({ name: crewmate.name });
			case "revoked":
				return refusedBy(s.scope);
			case "unreadable":
				return m.crew_capabilities_notice_unreadable();
			case "definition":
				return m.crew_capabilities_notice_definition();
			case "engine":
				return m.crew_capabilities_notice_engine({ engine });
			case "secret":
				return m.crew_capabilities_notice_secret({
					name: crewmate.name,
					secrets: s.secrets
						.filter((x) => !x.available)
						.map((x) => x.name)
						.join(", "),
				});
			default:
				return "";
		}
	};
</script>

{#if !crew.servers.find((h) => h.key === hostKey)?.capabilitiesCap}
	<p class="hint">{m.crew_capabilities_unsupported()}</p>
{:else if !eff}
	{#if caps.error}
		<LoadError
			message={m.crew_capabilities_load_failed()}
			detail={caps.error}
			retry={() => void caps.load()}
		/>
	{:else}
		<p class="hint">{m.common_state_loading()}</p>
	{/if}
{:else}
	<p class="hint">{m.crew_capabilities_intro({ name: crewmate.name })}</p>

	{#each toolsByGroup(eff.tools) as g (g.group)}
		<section class="card rows" aria-label={groupLabel(g.group)}>
			<div class="card-head"><span class="row-label">{groupLabel(g.group)}</span></div>
			{#each g.tools as t (t.name)}
				<div class="row">
					<div class="row-text">
						<code class="tool">{t.name}</code>
						{#if t.core}
							<span class="row-hint">{m.crew_capabilities_core({ name: crewmate.name })}</span>
						{:else if !t.granted}
							<span class="row-hint">
								{t.code === "unreadable"
									? m.crew_capabilities_notice_unreadable()
									: refusedBy(t.scope)}{t.reason ? ` ${t.reason}` : ""}
							</span>
						{/if}
					</div>
					<Switch
						aria-label={m.crew_capabilities_tool_switch({ name: crewmate.name, tool: t.name })}
						checked={t.granted}
						disabled={t.locked || caps.loading}
						onchange={(on) => void flip(() => caps.setTool(t.name, on))}
					/>
				</div>
			{/each}
		</section>
	{/each}

	<section class="card rows" aria-label={m.crew_capabilities_servers_title()}>
		<div class="card-head"><span class="row-label">{m.crew_capabilities_servers_title()}</span></div>
		{#if eff.servers.length > 0}
			<p class="row-hint">{m.crew_capabilities_trust_warning()}</p>
		{/if}
		{#if eff.servers.length === 0}
			<p class="row-hint empty">{m.crew_capabilities_servers_empty()}</p>
		{/if}
		{#each eff.servers as s (s.name)}
			<div class="row">
				<div class="row-text">
					<span class="row-label">{s.label} <code class="tool">{s.name}</code></span>
					{#if notice(s, eff.engine)}
						<span class="row-hint">{notice(s, eff.engine)}</span>
					{:else if s.granted}
						<span class="row-hint">
							{#each s.tools as t, i (t.name)}{i > 0 ? ", " : ""}{t.name} ({t.class === "read"
									? m.crew_capabilities_class_read()
									: m.crew_capabilities_class_external()}){/each}
						</span>
					{/if}
				</div>
				<Switch
					aria-label={m.crew_capabilities_server_switch({ name: crewmate.name, server: s.label })}
					checked={s.granted}
					disabled={s.locked || caps.loading}
					onchange={(on) => void flip(() => caps.setServer(s.name, on))}
				/>
			</div>
		{/each}
	</section>

	<p class="hint">{m.crew_capabilities_rollback_note()}</p>
{/if}

<style>
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.empty {
		padding: 12px 0;
	}
	.tool {
		font-size: 12px;
		font-family: var(--ca-font-mono, monospace);
	}
</style>
