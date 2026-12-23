<script lang="ts">
	/**
	 * ViewSwitcher — the segmented control for the crew views (Chat, Board, Needs you, Organization). Always visible in
	 * the header of Board, Needs you and Organization (ViewHeader, centred) and in the sidebar header, so a person who
	 * landed on a view (it is remembered across launches) can always see the way back. `compact` shows icons only, with
	 * the name as tooltip. The view on screen is `aria-current="page"` and drawn as a raised brand-coloured pill, which
	 * a hovered segment is not.
	 */
	import { BellRing, Columns3, MessageSquare, Network } from "@lucide/svelte";
	import { Tooltip } from "@codeatlasdev/ui";
	import { crewView, type CrewView } from "#lib/crew/crewView.svelte.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { compact = false, onpick }: { compact?: boolean; onpick?: (v: CrewView) => void } = $props();

	const waiting = $derived(crew.attentionEntries.filter((x) => x.entry.ready !== 0).length);
	const views = $derived<Array<{ id: CrewView; label: string; Icon: typeof MessageSquare }>>([
		{ id: "chat", label: m.crew_workspace_view_bar_chat(), Icon: MessageSquare },
		{ id: "board", label: m.crew_workspace_view_bar_board(), Icon: Columns3 },
		{ id: "attention", label: m.crew_chat_header_needs_you(), Icon: BellRing },
		{ id: "organization", label: m.crew_org_title(), Icon: Network },
	]);

	function pick(v: CrewView) {
		showView(v);
		onpick?.(v);
	}
</script>

<div class="switcher" class:compact role="group" aria-label={m.crew_workspace_view_bar_crew_view_switcher()}>
	{#each views as { id, label, Icon } (id)}
		{#snippet seg(props: Record<string, unknown> = {})}
			<button
				{...props}
				class="seg"
				class:active={crewView.value === id}
				aria-current={crewView.value === id ? "page" : undefined}
				aria-label={compact ? label : undefined}
				onclick={() => pick(id)}
			>
				<Icon size={13} aria-hidden="true" />
				{#if !compact}<span class="label" data-label={label}>{label}</span>{/if}
				{#if id === "attention" && waiting > 0}<span class="count">{waiting}</span>{/if}
			</button>
		{/snippet}
		{#if compact}
			<Tooltip content={label} side="bottom" delay={250}>
				{#snippet triggerChild(props)}{@render seg(props)}{/snippet}
			</Tooltip>
		{:else}
			{@render seg()}
		{/if}
	{/each}
</div>

<style>
	.switcher {
		display: inline-flex;
		gap: 2px;
		padding: 2px;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		flex: none;
	}
	.seg {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		padding: 4px 10px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 12px;
		font-weight: 500;
		cursor: default;
		transition:
			background 120ms ease,
			color 120ms ease,
			box-shadow 120ms ease;
	}
	@media (prefers-reduced-motion: reduce) {
		.seg {
			transition: none;
		}
	}
	.compact .seg {
		padding: 5px 9px;
	}
	/* The label also carries its bold form, hidden, so the segment keeps one width whichever view is active and the
	   centred switcher never shifts between views. */
	.label {
		display: inline-flex;
		flex-direction: column;
		align-items: center;
	}
	.label::after {
		content: attr(data-label);
		font-weight: 600;
		height: 0;
		overflow: hidden;
		visibility: hidden;
		pointer-events: none;
	}
	.seg:not(.active):hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.seg:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.seg.active {
		background: var(--ca-surface-base);
		color: var(--ca-brand-main);
		font-weight: 600;
		box-shadow:
			var(--ca-shadow-sm),
			inset 0 0 0 0.5px var(--ca-outline-subtle);
	}
	.count {
		min-width: 14px;
		height: 14px;
		padding: 0 4px;
		box-sizing: border-box;
		border-radius: 7px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 22%, transparent);
		color: var(--ca-semantic-warning);
		font-size: 10px;
		font-weight: 600;
		line-height: 14px;
		text-align: center;
	}
</style>
