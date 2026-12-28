<script lang="ts">
	import {
		Braces,
		ChevronDown,
		Cog,
		Copy,
		Database,
		ExternalLink,
		Globe,
		ListChecks,
		MemoryStick,
		Server,
	} from "@lucide/svelte";
	import type { ServiceDef, ServiceKind } from "#lib/api.ts";
	import type { Service } from "#lib/stores/projects.svelte.ts";
	import StatusRing from "#lib/components/StatusRing.svelte";
	import { memoryNote } from "./memoryFacts.ts";
	import { fmtMem } from "#lib/format.ts";
	import { m } from "#lib/i18n/m.ts";
	import { stateLabel } from "./stateLabel.ts";
	import { isAlive, offersBrowser } from "./serviceState.ts";

	const KIND_ICON = {
		web: Globe,
		api: Braces,
		database: Database,
		cache: MemoryStick,
		worker: Cog,
		task: ListChecks,
	} satisfies Record<ServiceKind, unknown>;

	/** Identity row of a service card: status ring, name, what it has to say, open, and the details toggle. */
	let {
		service,
		def,
		busy,
		open,
		errors,
		ontoggle,
		onopen,
	}: {
		service: Service;
		def: ServiceDef | undefined;
		busy: boolean;
		/** The details under this row are showing. */
		open: boolean;
		/** Error lines in the last 5 minutes. */
		errors: number;
		ontoggle: () => void;
		onopen: () => void;
	} = $props();

	let K = $derived(def ? KIND_ICON[def.kind] : Server);
	let note = $derived(memoryNote(service));
	/** A healthy service does not say its state: its green ring already did. */
	let quiet = $derived(service.state === "running" && !busy);
	/** `:3000 · 1% · 42 MB`: the port, and the measures once there are any. */
	let facts = $derived.by(() => {
		const port = service.port ?? def?.port;
		const measured = isAlive(service) && service.mem_mb != null;
		return [
			port ? `:${port}` : "",
			measured ? `${service.cpu ?? 0}%` : "",
			measured ? fmtMem(service.mem_mb ?? 0) : "",
		]
			.filter(Boolean)
			.join(" · ");
	});
</script>

<div class="top">
	<span class="ring" class:pulse={service.state === "running"}>
		<StatusRing state={busy ? "starting" : service.state} />
	</span>
	<div class="id">
		<div class="name">
			<K size={13} class="kind" />
			<span class="n">{service.name}</span>
			{#if service.restarts}
				<span class="badge" title={m.panel_card_head_restarts_since_the_stack_started()}>
					↻ {service.restarts}
				</span>
			{/if}
		</div>
		<!-- Always there, one line: a row is as tall running as failed, so nothing jumps. -->
		<div class="meta">
			{#if !quiet}
				<span class="state state-{service.state}">
					{stateLabel(service.state)}{service.completed_ok ? " ✓" : ""}
				</span>
			{/if}
			{#if errors}<span class="state-failed">{m.panel_status_errors_short({ count: errors })}</span>{/if}
			{#if note && !open}<span class="note-{note.tone}" title={note.title}>{note.text}</span>{/if}
			{#if service.paused_by}<span class="dim">
					{m.panel_card_head_paused_by({ paused_by: service.paused_by })}
				</span>{/if}
			{#if service.deselected}<span class="dim">{m.panel_card_head_not_selected()}</span>{/if}
			{#if facts}<span class="dim mono facts" title={facts}>{facts}</span>{/if}
		</div>
	</div>
	<button
		class="ico"
		aria-expanded={open}
		aria-label={m.panel_card_details({ name: service.name })}
		title={m.panel_card_details({ name: service.name })}
		onclick={(e) => {
			e.stopPropagation();
			ontoggle();
		}}
		ondblclick={(e) => e.stopPropagation()}
	>
		<ChevronDown size={14} />
	</button>
	{#if def?.target && (def.target.how === "copy" || offersBrowser(def))}
		{@const t = def.target}
		{@const address = service.url && t.how === "browser" ? service.url : t.url}
		<button
			class="ico"
			aria-label={t.how === "browser"
				? m.panel_card_head_open_url({ url: address })
				: m.panel_card_head_copy_url({ url: address })}
			title={t.how === "browser"
				? m.panel_card_head_open_url({ url: address })
				: m.panel_card_head_copy_url({ url: address })}
			onclick={(e) => {
				e.stopPropagation();
				onopen();
			}}
			ondblclick={(e) => e.stopPropagation()}
		>
			{#if t.how === "browser"}<ExternalLink size={14} />{:else}<Copy size={14} />{/if}
		</button>
	{/if}
</div>

<style>
	.top {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
	}
	/* A still halo behind the ring while the service is up (a settled state does not loop). */
	.ring {
		position: relative;
		display: grid;
		flex: none;
	}
	.ring.pulse::after {
		content: "";
		position: absolute;
		inset: 4px;
		border-radius: 50%;
		background: var(--ca-semantic-success);
		opacity: 0.18;
		transform: scale(1.2);
		pointer-events: none;
	}
	.id {
		min-width: 0;
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
	.name {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}
	.name :global(.kind) {
		/* On the middle of the name's capitals. */
		translate: 0 0.5px;
		color: var(--ca-text-secondary);
		flex: none;
	}
	.n {
		font-weight: 650;
		font-size: 13.5px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.badge {
		flex: none;
		font-size: 10.5px;
		padding: 0 5px;
		border-radius: 8px;
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 14%, transparent);
	}
	.meta {
		display: flex;
		gap: 8px;
		min-width: 0;
		height: 16px;
		overflow: hidden;
		white-space: nowrap;
		font-size: 11.5px;
		line-height: 16px;
	}
	/* In a longer language the words keep their room and the numbers give way, saying so. */
	.meta > * {
		flex: none;
	}
	.meta > .facts {
		flex: 0 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.state {
		color: var(--ca-text-secondary);
	}
	.state-running {
		color: var(--ca-semantic-success);
	}
	.state-failed,
	.state-unhealthy {
		color: var(--ca-semantic-error);
	}
	.state-starting,
	.state-degraded {
		color: var(--ca-semantic-warning);
	}
	.dim {
		color: var(--ca-text-secondary);
	}
	.note-warn {
		color: var(--ca-semantic-warning);
	}
	.note-error {
		color: var(--ca-semantic-error);
	}
	.ico {
		flex: none;
		display: grid;
		place-items: center;
		width: 26px;
		height: 26px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		transition: background 120ms ease-out;
	}
	.ico:hover {
		background: color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 14%, transparent);
		color: var(--ca-text-primary);
	}
	.ico[aria-expanded="true"] :global(svg) {
		rotate: 180deg;
	}
	@media (prefers-reduced-motion: reduce) {
		.ring.pulse::after {
			animation: none;
		}
	}
</style>
