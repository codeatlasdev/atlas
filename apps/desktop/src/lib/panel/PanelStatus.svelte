<script lang="ts">
	import {
		Button,
		ButtonGroup,
		DropdownMenu,
		DropdownMenuItem,
		DropdownMenuLabel,
		Spinner,
	} from "@codeatlasdev/ui";
	import {
		ChevronDown,
		CircleCheck,
		CircleDot,
		Play,
		RotateCw,
		ScrollText,
		TriangleAlert,
	} from "@lucide/svelte";
	import type { ServiceDef } from "#lib/api.ts";
	import { stateLabel } from "./stateLabel.ts";
	import { namesLabel, type ServiceRow, type Verdict } from "./overview.ts";
	import { problemText, splitDocker } from "./serviceState.ts";
	import { upLabel } from "./metrics.ts";
	import QuickLinks from "./QuickLinks.svelte";
	import { m } from "#lib/i18n/m.ts";

	/** The one block at the top: what needs you now, and the one thing to do about it. */
	let {
		verdict,
		services,
		apps,
		lines,
		uptime,
		restarts,
		errors,
		busy,
		disabled,
		profiles,
		onstart,
		onlogs,
		onrestart,
	}: {
		verdict: Verdict;
		services: ServiceRow[];
		/** Services a browser can open. */
		apps: ServiceDef[];
		/** The line that explains each service: its last error, else its last line. */
		lines: Record<string, string>;
		/** Milliseconds since the stack came up, or null. */
		uptime: number | null;
		restarts: number;
		errors: number;
		busy: boolean;
		disabled: boolean;
		profiles: string[];
		onstart: (profiles?: string[]) => void;
		onlogs: (name: string) => void;
		onrestart: (name: string) => void;
	} = $props();

	/** Problems told in full here; the rest are red rows below. */
	const SHOWN = 3;

	let tone = $derived(
		verdict.kind === "problem"
			? verdict.problems.some((s) => s.state !== "degraded")
				? "fail"
				: "warn"
			: verdict.kind === "up"
				? "ok"
				: verdict.kind === "starting"
					? "warn"
					: "off",
	);

	let title = $derived.by(() => {
		const { kind, problems, up, total } = verdict;
		if (kind === "stopped") return m.panel_status_stopped();
		if (kind === "starting") return m.panel_status_starting({ up, total });
		if (kind === "up")
			return total === 1
				? m.panel_status_one_up({ name: services.find((s) => s.state === "running")?.name ?? "" })
				: m.panel_status_all_up({ total });
		if (kind === "partial") return m.panel_status_some_up({ up, total });
		if (problems.length > 1) return m.panel_status_need_you({ count: problems.length });
		const [p] = problems;
		if (p.state === "failed") return m.panel_status_failed({ name: p.name });
		if (p.state === "unhealthy") return m.panel_status_unhealthy({ name: p.name });
		return m.panel_status_degraded({ name: p.name });
	});

	let split = $derived(splitDocker(verdict.problems));

	let signals = $derived(
		[
			restarts ? m.panel_status_restarts({ count: restarts }) : "",
			errors ? m.panel_status_errors({ count: errors }) : "",
		].filter(Boolean),
	);
</script>

<section class="status {tone}" data-tour="panel-kpis" aria-live="polite">
	<div class="head">
		<span class="icon">
			{#if verdict.kind === "starting"}<Spinner size={22} />
			{:else if tone === "ok"}<CircleCheck size={28} />
			{:else if tone === "off"}<CircleDot size={28} />
			{:else}<TriangleAlert size={28} />{/if}
		</span>
		<div class="words">
			<h2>{title}</h2>
			{#if verdict.kind === "stopped"}
				<p>
					{m.panel_start_invite_starts({ count: verdict.total })}
					<span class="mono"
						>{namesLabel(services.filter((s) => s.state !== "disabled").map((s) => s.name))}</span
					>
				</p>
			{:else}
				<p>
					{#if uptime != null && verdict.kind !== "starting"}<span>{upLabel(uptime)}</span>{/if}
					{#each signals as s (s)}<span class="signal">{s}</span>{/each}
				</p>
			{/if}
		</div>
		{#if verdict.kind === "stopped"}
			<ButtonGroup aria-label={m.panel_start_invite_start()}>
				<Button disabled={busy || disabled} onclick={() => onstart()}>
					{#snippet leading()}{#if busy}<Spinner size={13} />{:else}<Play
								size={13}
								fill="currentColor"
							/>{/if}{/snippet}
					{m.panel_start_invite_start()}
				</Button>
				{#if profiles.length}
					<DropdownMenu align="end">
						{#snippet triggerChild(props)}
							<Button
								{...props}
								disabled={busy || disabled}
								aria-label={m.shell_project_header_start_with_profile()}
							>
								<!-- An icon alone goes in the icon slot, which centres it. -->
								{#snippet leading()}<ChevronDown size={14} />{/snippet}
							</Button>
						{/snippet}
						<DropdownMenuLabel>{m.shell_project_header_start_with_profile()}</DropdownMenuLabel>
						{#each profiles as prof (prof)}
							<DropdownMenuItem onclick={() => onstart([prof])}>{prof}</DropdownMenuItem>
						{/each}
					</DropdownMenu>
				{/if}
			</ButtonGroup>
		{/if}
	</div>

	<!-- One lamp per service: how many, and which colour, before any word. -->
	<div class="lamps" aria-hidden="true">
		{#each services as s (s.name)}<i class="s-{s.state}" title="{s.name}: {stateLabel(s.state)}"></i>{/each}
	</div>

	{#if verdict.problems.length}
		<ul class="problems">
			{#if split.docker.length}
				<li class="s-failed" data-docker>
					<div class="what">
						<b>{split.docker.map((s) => s.name).join(", ")}</b>
						<span>{problemText(split.docker[0])}</span>
						<div class="acts">
							<Button size="sm" onclick={() => split.docker.forEach((s) => onrestart(s.name))}>
								{#snippet leading()}<RotateCw size={13} />{/snippet}
								{m.panel_status_try_again()}
							</Button>
						</div>
					</div>
				</li>
			{/if}
			{#each split.others.slice(0, SHOWN) as p (p.name)}
				<li class="s-{p.state}">
					<div class="what">
						<b>{p.name}</b>
						<span>{problemText(p)}</span>
						<div class="acts">
							<Button
								size="sm"
								variant="ghost"
								onclick={() => onlogs(p.name)}
								aria-label={m.panel_service_card_view_logs_of_name({ name: p.name })}
							>
								{#snippet leading()}<ScrollText size={13} />{/snippet}
								{m.shell_commands_logs()}
							</Button>
							<Button size="sm" onclick={() => onrestart(p.name)}>
								{#snippet leading()}<RotateCw size={13} />{/snippet}
								{m.panel_service_grid_restart()}
							</Button>
						</div>
					</div>
					{#if lines[p.name]}
						<pre class="line mono ca-selectable" title={lines[p.name]}>{lines[p.name]}</pre>
					{/if}
				</li>
			{/each}
		</ul>
		{#if split.others.length > SHOWN}
			<p class="more">{m.panel_status_more({ count: split.others.length - SHOWN })}</p>
		{/if}
	{:else if apps.length && verdict.kind !== "stopped"}
		<QuickLinks
			services={apps}
			upNames={new Set(services.filter((s) => s.state === "running").map((s) => s.name))}
		/>
	{/if}
</section>

<style>
	.status {
		--tone: var(--ca-text-secondary);
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding: 16px 18px;
		border-radius: 14px;
		background: color-mix(in oklab, var(--tone) 8%, var(--ca-surface-raised));
		box-shadow: 0 0 0 0.5px color-mix(in oklab, var(--tone) 40%, transparent);
		min-width: 0;
	}
	.status.ok {
		--tone: var(--ca-semantic-success);
	}
	.status.warn {
		--tone: var(--ca-semantic-warning);
	}
	.status.fail {
		--tone: var(--ca-semantic-error);
	}
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px 14px;
	}
	.icon {
		display: inline-flex;
		color: var(--tone);
	}
	.words {
		flex: 1;
		min-width: 200px;
	}
	h2 {
		margin: 0;
		font-size: 22px;
		font-weight: 700;
		letter-spacing: -0.02em;
		line-height: 1.25;
		overflow-wrap: anywhere;
	}
	p {
		display: flex;
		flex-wrap: wrap;
		gap: 2px 12px;
		margin: 2px 0 0;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	p:empty {
		display: none;
	}
	.signal {
		color: var(--ca-semantic-warning);
	}
	.lamps {
		display: flex;
		gap: 3px;
		height: 6px;
	}
	.lamps i {
		flex: 1;
		max-width: 64px;
		border-radius: 3px;
		background: var(--ca-outline-subtle);
	}
	.lamps .s-running {
		background: var(--ca-semantic-success);
	}
	.lamps .s-starting,
	.lamps .s-degraded {
		background: var(--ca-semantic-warning);
	}
	.lamps .s-failed,
	.lamps .s-unhealthy {
		background: var(--ca-semantic-error);
	}
	.problems {
		display: flex;
		flex-direction: column;
		gap: 12px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	.what {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 10px;
		font-size: 13px;
	}
	.what span {
		color: var(--ca-text-secondary);
	}
	.acts {
		display: flex;
		gap: 6px;
		margin-left: auto;
	}
	/* The service's own words, as its terminal printed them. */
	.line {
		margin: 0;
		padding: 8px 12px;
		border-radius: 8px;
		border-left: 3px solid var(--ca-semantic-error);
		background: var(--ca-surface-sunken);
		font-size: 12.5px;
		line-height: 1.45;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		overflow: hidden;
	}
	.s-degraded .line {
		border-left-color: var(--ca-semantic-warning);
	}
	.more {
		margin: 0;
	}
</style>
