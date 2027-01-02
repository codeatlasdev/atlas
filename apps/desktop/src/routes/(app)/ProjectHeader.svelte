<script lang="ts">
	import { said } from "#lib/shell/said.ts";
	import {
		Button,
		DropdownMenu,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		Spinner,
	} from "@codeatlasdev/ui";
	import {
		ChevronDown,
		Code,
		Ellipsis,
		PanelBottom,
		PanelLeft,
		Pin,
		PinOff,
		Play,
		Save,
		Square,
		Trash2,
	} from "@lucide/svelte";
	import { api, type ProjectView } from "#lib/api.ts";
	import Tip from "#lib/components/Tip.svelte";
	import { removeProject } from "#lib/components/sidebar/projects.ts";
	import PanelOps from "#lib/panel/PanelOps.svelte";
	import Crumbs from "#lib/shell/Crumbs.svelte";
	import NotificationsBell from "#lib/shell/NotificationsBell.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { docks, toggleDock } from "#lib/stores/docks.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { summarize } from "#lib/panel/metrics.ts";
	import { m } from "#lib/i18n/m.ts";

	let { p }: { p: ProjectView } = $props();

	let live = $derived(store.live[p.id]);
	let busy = $derived(!!store.busy[`stack:${p.id}`]);
	let cfg = $derived(store.configs[p.id]);
	/** The config is read and names no service: there is nothing to start. */
	let empty = $derived(cfg?.services.length === 0 && !p.running && !p.error);
	let health = $derived(
		summarize(
			(p.running && live?.services.length ? live.services : (cfg?.services ?? [])).map((s) =>
				"state" in s ? s.state : "stopped",
			),
			p.running,
		),
	);

	const DOCKS = [
		{
			side: "left",
			label: () => m.shell_commands_toggle_left_dock(),
			command: "workspace::ToggleLeftDock",
			icon: PanelLeft,
		},
		{
			side: "bottom",
			label: () => m.shell_commands_toggle_bottom_dock(),
			command: "workspace::ToggleBottomDock",
			icon: PanelBottom,
		},
	] as const;

	/** The project's own panel offers the one Start of a stopped stack: the header does not say it twice. */
	let onPanel = $derived(ws.focusedTab(p.id)?.kind === "services");

	/** A chat is on screen: the pill is the project's services, not that conversation, and says so. */
	let chatShown = $derived(
		ws.doc.groups.some((g) => g.worktreeId === ws.home(p.id) && ws.tab(g.activeTab)?.kind === "chat"),
	);

	/** Write the detected config as atlas.yaml; the project then reloads as file-backed. */
	async function saveConfig(id: string) {
		const saved = await store.run(`save:${id}`, () => api.saveConfig(id));
		if (!saved) return;
		said(m.shell_project_header_saved_atlas_yaml(), "saved");
		await store.refresh();
		void store.loadConfig(id);
	}

	/** A plain folder: explorer and editor only. */
	let folder = $derived(p.kind === "folder");

	/** "Use as project": the folder keeps its files; it gets the services, Changes and PR parts of the app. */
	async function promote(id: string) {
		const done = await store.run(`promote:${id}`, async () => (await api.promote(id), true));
		if (!done) return;
		await store.refresh();
		void store.loadConfig(id);
	}
</script>

<header data-tauri-drag-region class:inset={!docks.sidebar}>
	<ShowSidebar />
	<Crumbs />
	{#if folder}
		<span class="detected" title={m.shell_project_header_a_plain_folder_atlas_shows()}>
			{m.shell_project_header_folder()}
		</span>
	{:else if !empty}
		<span class="pill t-{health.tone}" title={health.label}>
			{#if chatShown}<span>{m.project_chat_services()}</span>{/if}
			<span class="dot" class:pulse={health.tone === "ok"}></span>{health.label}
		</span>
	{/if}
	{#if !folder && !empty && p.config_source === "detected"}
		<span class="config-hint">
			<span class="detected" title={m.shell_project_header_no_atlas_yaml_in_this()}>
				{m.shell_project_header_auto_detected()}
			</span>
			<Button
				variant="ghost"
				size="sm"
				disabled={!!store.busy[`save:${p.id}`]}
				onclick={() => saveConfig(p.id)}
			>
				{m.shell_project_header_save_as_atlas_yaml()}
			</Button>
		</span>
	{/if}
	<div class="grow" data-tauri-drag-region></div>
	<div class="actions">
		<NotificationsBell />
		{#if docks.zoomed}
			<!-- In the place of the dock buttons (a zoomed pane has no docks), so the crumbs keep their width. -->
			{@render layoutChip()}
		{:else}
			<div class="docks" role="group" aria-label={m.shell_project_header_docks()}>
				{#each DOCKS as d (d.side)}
					<Tip label={d.label()} command={d.command} hint={m.shell_project_header_dock_hint()}>
						{#snippet child(props)}
							<button
								{...props}
								class="dock-btn"
								class:on={docks[d.side]}
								aria-label={d.label()}
								aria-pressed={docks[d.side]}
								onclick={() => toggleDock(d.side)}
							>
								<d.icon size={15} />
							</button>
						{/snippet}
					</Tip>
				{/each}
				{#if docks.centered}{@render layoutChip()}{/if}
			</div>
		{/if}
		{#if folder}
			<Button
				variant="ghost"
				size="sm"
				disabled={!!store.busy[`promote:${p.id}`]}
				onclick={() => promote(p.id)}
			>
				{m.shell_project_header_use_as_project()}
			</Button>
		{:else}
			<div class="ops" role="group" aria-label={m.shell_project_header_activity_and_actions()}>
				{#if p.running}
					{@render run(m.shell_project_header_stop(), undefined, () => api.stop(p.id))}
				{:else if !onPanel && !empty}
					{@render run(m.shell_project_header_start(), m.shell_project_header_stack_hint(), () =>
						api.start(p.id),
					)}
					{#if p.profiles.length}
						<DropdownMenu align="end">
							{#snippet triggerChild(props)}
								<button
									type="button"
									{...props}
									class="dock-btn profiles"
									disabled={busy || !!p.error}
									aria-label={m.shell_project_header_start_with_profile()}
								>
									<ChevronDown size={12} />
								</button>
							{/snippet}
							<DropdownMenuLabel>{m.shell_project_header_start_with_profile()}</DropdownMenuLabel>
							{#each p.profiles as prof (prof)}
								<DropdownMenuItem onclick={() => store.run(`stack:${p.id}`, () => api.start(p.id, [prof]))}>
									{prof}
								</DropdownMenuItem>
							{/each}
						</DropdownMenu>
					{/if}
				{/if}
				<PanelOps project={p} />
			</div>
		{/if}
		<DropdownMenu align="end">
			{#snippet triggerChild(props)}
				<button type="button" {...props} class="more" aria-label={m.shell_project_header_project_menu()}>
					<Ellipsis size={16} />
				</button>
			{/snippet}
			<DropdownMenuItem onclick={() => store.run("ed", () => api.openEditor(p.id))}>
				{#snippet icon()}<Code size={14} />{/snippet}
				{m.shell_project_header_open_in_external_editor()}
			</DropdownMenuItem>
			<!-- The header drops its own button when it is narrow. -->
			{#if !folder && !empty && p.config_source === "detected"}
				<DropdownMenuItem onclick={() => saveConfig(p.id)}>
					{#snippet icon()}<Save size={14} />{/snippet}
					{m.shell_project_header_save_as_atlas_yaml()}
				</DropdownMenuItem>
			{/if}
			<DropdownMenuItem onclick={() => store.run("pin", () => api.pin(p.id, !p.pinned))}>
				{#snippet icon()}{#if p.pinned}<PinOff size={14} />{:else}<Pin size={14} />{/if}{/snippet}
				{p.pinned ? m.shell_project_header_unpin() : m.shell_project_header_pin_to_top()}
			</DropdownMenuItem>
			{#if !p.parent}
				<DropdownMenuSeparator />
				<DropdownMenuItem variant="destructive" onclick={() => removeProject(p.id)}>
					{#snippet icon()}<Trash2 size={14} />{/snippet}
					{m.shell_project_header_remove_from_atlas()}
				</DropdownMenuItem>
			{/if}
		</DropdownMenu>
	</div>
</header>

<!-- Start and Stop are one more action of the project, first among them; only Start has a colour. -->
{#snippet run(label: string, hint: string | undefined, go: () => Promise<unknown>)}
	<Tip {label} {hint}>
		{#snippet child(props)}
			<button
				{...props}
				type="button"
				class="dock-btn"
				class:start={!p.running}
				aria-label={label}
				disabled={busy || (!p.running && !!p.error)}
				onclick={() => store.run(`stack:${p.id}`, go)}
			>
				{#if busy}<Spinner size={13} />{:else if p.running}<Square
						size={12}
						fill="currentColor"
					/>{:else}<Play size={13} fill="currentColor" />{/if}
			</button>
		{/snippet}
	</Tip>
{/snippet}

{#snippet layoutChip()}
	<Lazy load={() => import("#lib/shell/LayoutChip.svelte")} props={{}} />
{/snippet}

<style>
	/* One row, --title-row tall (app.css): the same band as the macOS traffic lights, whose centre is that row's
	   (trafficLightPosition in tauri.conf.json, pinned by lib/trafficLights.test.ts). The crumb
	   truncates first; the actions never wrap. */
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		height: var(--title-row);
		flex: none;
		/* The crumbs answer to this row's width (Crumbs.svelte). */
		container: title-row / inline-size;
		padding: 0 10px 0 10px;
		transition: padding-left var(--dur-slow) var(--ease);
	}
	/* Sidebar hidden: the content reaches the window's left edge, so keep clear of the traffic lights. */
	header.inset {
		padding-left: var(--lights-inset);
	}
	/* Windows and Linux: no traffic lights to clear on the left. */
	:global(html.opaque-window) header.inset {
		padding-left: 10px;
	}
	/* Windows and floating Linux: the caption buttons sit over the row's right end (WindowControls.svelte). The band
	   only widens the row's own padding: a tiling WM has no buttons (--caption-controls 0px) and keeps its 10px (#739). */
	:global(html.custom-chrome) header {
		padding-right: max(10px, var(--caption-controls));
	}
	header > :global(.crumbs) {
		flex: 0 1 auto;
		min-width: 0;
		/* Never drawn over what follows it, however little room is left. */
		overflow: clip;
		overflow-clip-margin: 3px;
	}
	.config-hint {
		display: contents;
	}
	/* The actions never shrink, so the hints about the config go first: at a 1200 px window they took all the room and
	   the location was 0 px wide. The project menu still saves the detected config. */
	@container title-row (max-width: 1080px) {
		.config-hint {
			display: none;
		}
	}
	.pill {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		flex: none;
		align-self: center;
		padding: 0 8px 0 7px;
		height: 22px;
		border-radius: 10px;
		font-size: 11.5px;
		font-weight: 550;
		color: var(--c);
		background: color-mix(in oklab, var(--c) 13%, transparent);
		--c: var(--ca-text-secondary);
		transition:
			background 200ms ease-out,
			color 200ms ease-out;
	}
	.pill.t-ok {
		--c: var(--ca-semantic-success);
	}
	.pill.t-warn {
		--c: var(--ca-semantic-warning);
	}
	.pill.t-fail {
		--c: var(--ca-semantic-error);
	}
	/* Quiet marker: the stack comes from detection, not from a file (the button next to it saves one). */
	.detected {
		flex: none;
		padding: 1px 7px;
		border-radius: 10px;
		font-size: 11px;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-text-secondary) 10%, transparent);
	}
	.dot {
		position: relative;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--c);
	}
	/* Healthy is a settled state: a still halo, no loop (one infinite animation keeps WebKitGTK compositing at 60 fps). */
	.dot.pulse::after {
		content: "";
		position: absolute;
		inset: 0;
		border-radius: 50%;
		background: color-mix(in oklab, var(--c) 55%, transparent);
		transform: scale(2);
		opacity: 0.5;
	}
	.grow {
		flex: 1 1 24px;
		align-self: stretch;
		min-width: 24px;
	}
	.actions {
		flex: none;
		display: flex;
		align-items: center;
		gap: 4px;
		white-space: nowrap;
	}
	.more {
		border: 0;
		background: none;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		border-radius: 7px;
		color: var(--ca-text-secondary);
		transition:
			background 120ms ease-out,
			color 120ms ease-out;
	}
	.more:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.docks,
	.ops {
		display: inline-flex;
		align-items: center;
		gap: 1px;
		padding: 2px;
		border-radius: 8px;
		background: color-mix(in oklab, var(--ca-text-primary) 5%, transparent);
	}
	.dock-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 24px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		transition:
			background 120ms ease-out,
			color 120ms ease-out;
	}
	.dock-btn:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.dock-btn.start {
		color: var(--space-accent-text, var(--ca-brand-main));
	}
	.dock-btn.profiles {
		width: 18px;
	}
	.dock-btn:disabled {
		opacity: 0.5;
	}
	.dock-btn.on {
		color: var(--space-accent-text, var(--ca-brand-main));
		background: var(--ca-surface-raised);
		box-shadow:
			var(--ca-shadow-xs),
			0 0 0 0.5px var(--ca-outline-subtle);
	}
</style>
