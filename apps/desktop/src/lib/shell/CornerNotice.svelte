<script lang="ts">
	/**
	 * A message card of the corner. It takes the size of what it says: the thing it is about, the title, its one action
	 * and the close button on one row. A body is a second row and two actions a row of their own, both as wide as the
	 * card: the close button takes its corner only, never a column. The role follows the kind: an error
	 * (`alert`) is announced at once, a toast (`status`) politely, a suggestion is a named group that is not announced.
	 */
	import { CircleCheck, Info, OctagonAlert, TriangleAlert, X } from "@lucide/svelte";
	import type { Component, Snippet } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import CornerCard from "./CornerCard.svelte";
	import type { CardKind } from "./cornerPlan.ts";
	import type { Mark } from "./notice.svelte.ts";

	type Tone = "neutral" | "error" | "warning" | "success" | "info" | "brand";

	interface Props {
		id: string;
		kind: Exclude<CardKind, "checklist">;
		tone?: Tone;
		title: string;
		/** Plain second line; `children` does the same with markup. */
		body?: string;
		/** The thing it is about (or what happened to it), drawn on the left. */
		mark?: Mark;
		/** Replaces the tone's icon. */
		icon?: Component<{ size?: number; strokeWidth?: number }>;
		/** "×3": how many times the same thing happened. */
		count?: number;
		/** Two actions: they take a row of their own. */
		pair?: boolean;
		/** How long the card lives and how much of it is gone: drawn as a line that stops while its time does. */
		life?: { total: number; gone: () => number };
		ondismiss?: () => void;
		onpause?: () => void;
		onresume?: () => void;
		/** What changing means "it happened again" (default: the count): see `CornerCard`. */
		rev?: unknown;
		children?: Snippet;
		actions?: Snippet;
	}

	let {
		id,
		kind,
		tone = "neutral",
		title,
		body,
		mark,
		icon,
		count = 1,
		pair = false,
		life,
		ondismiss,
		onpause,
		onresume,
		rev,
		children,
		actions,
	}: Props = $props();

	const ICONS = {
		error: OctagonAlert,
		warning: TriangleAlert,
		success: CircleCheck,
		info: Info,
		neutral: Info,
	};
	let Icon = $derived(icon ?? ICONS[tone as keyof typeof ICONS]);
	let role = $derived(kind === "alert" ? "alert" : kind === "toast" ? "status" : "group") as
		"alert" | "status" | "group";
	/** A problem is drawn with what startup already has: it never waits for a chunk. */
	let shown = $derived(kind === "alert" ? undefined : mark);
	let described = $derived(!!(body || children));
	let paused = $state(false);
</script>

<CornerCard
	{id}
	{kind}
	{role}
	label={title}
	{ondismiss}
	onpause={() => ((paused = true), onpause?.())}
	onresume={() => ((paused = false), onresume?.())}
	rev={rev ?? count}
>
	<div class="notice" data-tone={tone} class:described class:pair>
		<!-- Keyed by what the card says: when an Undo answers, the thing comes back in. -->
		{#key title}{#if shown?.agent}
				<span class="mark bare" aria-hidden="true"><AgentLogo agent={shown.agent} size={24} /></span>
			{:else if shown?.crewmate}
				<span class="mark bare" aria-hidden="true">
					<Lazy
						load={() => import("#lib/crew/CrewmateFace.svelte")}
						props={{ seed: shown.crewmate.id, look: shown.crewmate.look, size: 28, state: "idle" }}
					/>
				</span>
			{:else if shown?.verb || shown?.project}
				<span class="mark" class:bare={shown.project} aria-hidden="true">
					<Lazy load={() => import("./VerbMark.svelte")} props={shown} />
				</span>
			{:else if Icon}
				<span class="mark" aria-hidden="true"><Icon size={17} strokeWidth={1.9} /></span>
			{/if}{/key}
		<b class="title">{title}</b>
		{#if body}<span class="body">{body}</span>{:else if children}<span class="body">
				{@render children()}
			</span>{/if}
		{#if count > 1}<span class="count" aria-hidden="true">×{count}</span>{/if}
		{#if actions}<div class="actions">{@render actions()}</div>{/if}
		{#if ondismiss}
			<button class="x" type="button" aria-label={m.shell_chrome_corner_notice_dismiss()} onclick={ondismiss}>
				<X size={13} />
			</button>
		{/if}
		{#if life}
			{#key rev}
				<i
					class="life"
					aria-hidden="true"
					class:paused
					style:--life="{life.total}ms"
					style:animation-delay="-{life.gone()}ms"
				></i>
			{/key}
		{/if}
	</div>
</CornerCard>

<style>
	/* The same 8px left and right: the mark starts there and the last button ends there. */
	.notice {
		position: relative;
		display: grid;
		grid-template-columns: auto minmax(0, 1fr) auto auto auto;
		grid-template-areas: "mark title count actions x";
		align-items: center;
		column-gap: 8px;
		min-height: 44px;
		box-sizing: border-box;
		padding: 7px 8px;
		overflow: hidden;
		border-radius: inherit;
	}
	.described {
		grid-template-areas:
			"mark title count actions x"
			". body body body body";
		align-items: start;
		row-gap: 2px;
	}
	.pair {
		grid-template-areas:
			"mark title count count x"
			". actions actions actions actions";
		row-gap: 8px;
	}
	.described.pair {
		grid-template-areas:
			"mark title count count x"
			". body body body body"
			". actions actions actions actions";
		row-gap: 2px;
	}
	.described.pair .actions {
		margin-top: 6px;
	}
	.mark {
		grid-area: mark;
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border-radius: 9px;
		color: var(--ca-text-secondary);
		background: var(--ca-action-hover);
		animation: mark-in 420ms var(--ease) both;
	}
	.mark.bare {
		background: none;
	}
	.mark :global(svg) {
		max-width: 100%;
	}
	.mark :global(svg[data-verb]) {
		width: 20px;
		height: 20px;
	}
	/* The removed thing drops into place; nothing loops. */
	.mark:has(:global([data-verb="removed"])) {
		animation-name: mark-drop;
	}
	@keyframes mark-in {
		from {
			transform: scale(0.5);
			opacity: 0;
		}
		60% {
			transform: scale(1.12);
			opacity: 1;
		}
	}
	@keyframes mark-drop {
		from {
			transform: translateY(-10px) rotate(-12deg);
			opacity: 0;
		}
		70% {
			transform: translateY(2px);
			opacity: 1;
		}
	}
	[data-tone="error"] .mark:not(.bare) {
		color: var(--ca-semantic-error);
		background: color-mix(in oklab, var(--ca-semantic-error) 14%, transparent);
	}
	[data-tone="warning"] .mark:not(.bare) {
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 14%, transparent);
	}
	[data-tone="success"] .mark:not(.bare) {
		color: var(--ca-semantic-success);
		background: color-mix(in oklab, var(--ca-semantic-success) 14%, transparent);
	}
	[data-tone="info"] .mark:not(.bare),
	[data-tone="brand"] .mark:not(.bare) {
		color: var(--space-accent, var(--ca-brand-main));
		background: color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 14%, transparent);
	}
	.title {
		grid-area: title;
		min-width: 0;
		font-size: 12.5px;
		font-weight: 600;
		line-height: 17px;
		overflow-wrap: anywhere;
		text-wrap: pretty;
	}
	/* Two rows: the mark and the close button are centred on the first line, not on the card. */
	.described .title {
		padding-top: 5.5px;
	}
	.body {
		grid-area: body;
		min-width: 0;
		line-height: 1.35;
		text-wrap: pretty;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		overflow: hidden;
		overflow-wrap: anywhere;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.actions {
		grid-area: actions;
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 6px;
	}
	/* A 28px button (app.css) keeps one row at 44px, and on two rows shares the first line's centre with the title. */
	.described .x,
	.pair .x {
		margin-top: 1px;
	}
	/* The quiet action of a card (Undo, Details): a real button, brand text on a quiet fill. */
	.actions :global(.ca-btn--glass) {
		color: var(--ca-brand-main);
		font-weight: 600;
		background: color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 14%, transparent);
		border-color: transparent;
		box-shadow: none;
	}
	.count {
		grid-area: count;
		font: 11px var(--mono);
		color: var(--ca-text-secondary);
	}
	.x {
		grid-area: x;
		display: grid;
		place-items: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: var(--ca-radius-sm);
		background: none;
		color: var(--ca-text-secondary);
		cursor: pointer;
	}
	.x:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.life {
		position: absolute;
		left: 0;
		right: 0;
		bottom: 0;
		height: 2px;
		background: var(--space-accent, var(--ca-brand-main));
		transform-origin: left;
		animation: life var(--life) linear both;
	}
	.life.paused {
		animation-play-state: paused;
	}
	@keyframes life {
		to {
			transform: scaleX(0);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.mark {
			animation: none;
		}
		/* The time left is a state, not a flourish: it stays, in steps. app.css ends every animation at once here
		   (`!important`), which would empty the line. */
		.life {
			animation-duration: var(--life) !important;
			animation-timing-function: steps(8, end);
		}
	}
</style>
