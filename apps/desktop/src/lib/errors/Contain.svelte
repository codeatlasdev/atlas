<script lang="ts">
	/**
	 * Containment: a crash inside `children` becomes an error card in this spot only, the rest of the window keeps
	 * working. Every view has one. `<svelte:boundary>` catches render/effect errors, not event handlers (see
	 * `errors.svelte.ts`). The card goes away when `identity` changes (another worktree, panel or tab), and when the
	 * same error comes back after Retry it puts a recovery first: `recover`, else `close`, else reloading the window.
	 */
	import { untrack, type Snippet } from "svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { reloadWindow } from "#lib/shell/reload.ts";
	import { errors } from "./errors.svelte.ts";
	import { messageOf, report, type ErrorReport } from "./report.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		children,
		where,
		kind,
		file,
		title,
		hint,
		close,
		closeLabel,
		recover,
		identity,
		variant = "pane",
		titlebar = false,
	}: {
		children: Snippet;
		/** What is rendering: `Editor`, `Right sidebar`… */
		where: string;
		kind?: string;
		/** The file or data it was showing. */
		file?: string;
		title?: string;
		hint?: string;
		close?: () => void;
		closeLabel?: string;
		/** A way out that does not read the same data again. */
		recover?: { label?: string; layout?: boolean; run: () => void | Promise<void> };
		/** What is being shown: a change drops the card and renders again. */
		identity?: string | boolean;
		/** `bar`: one line, for a header. `overlay`: a floating card, for a dialog with no spot of its own. */
		variant?: "pane" | "bar" | "overlay" | "fullscreen";
		/** This spot holds the title band: keep it clear, and draggable, above the card. */
		titlebar?: boolean;
	} = $props();

	let version = $state<string | undefined>();
	$effect(() => void errors.version().then((v) => (version = v)));
	/** Machine facts and recent breadcrumbs, added once the card is up (never blocks showing it). */
	let enriched = $state<ErrorReport | undefined>();

	let reset: (() => void) | undefined;
	let last: string | undefined;
	let repeated = $state(false);

	function onerror(e: unknown, again: () => void) {
		reset = again;
		const message = messageOf(e);
		repeated = message === last;
		last = message;
		// The boundary swallows the error, so the window `error` event never fires: log it here.
		errors.log([where, kind, file].filter(Boolean).join(" "), message, e);
	}

	function retry() {
		const r = reset;
		reset = undefined;
		r?.();
	}

	let shown = untrack(() => identity);
	$effect(() => {
		if (identity === shown) return;
		shown = identity;
		last = undefined;
		untrack(retry);
	});

	/** The recovery, and then another render: what it changed may be all the view needed. */
	function wayOut() {
		// A missing label is the card's own: "Close tab", or "Reload window" with nothing else to offer.
		const out: NonNullable<typeof recover> =
			recover ?? (close ? { label: closeLabel, run: close } : { run: reloadWindow });
		return {
			...out,
			isClose: out.run === close,
			run: () => void Promise.resolve(out.run()).then(retry),
		};
	}
</script>

<svelte:boundary {onerror}>
	{@render children()}
	{#snippet failed(error)}
		{@const base = report(error, { where, kind, file, version })}
		{@const out = repeated ? wayOut() : undefined}
		{void errors.enrich(base).then((r) => (enriched = r))}
		{#if titlebar}
			<div class="column">
				<div class="titlebar" data-tauri-drag-region></div>
				{@render panel()}
			</div>
		{:else}
			{@render panel()}
		{/if}
		{#snippet panel()}
			<Lazy
				load={() => import("./ErrorPanel.svelte")}
				props={{
					report: enriched?.message === base.message ? enriched : base,
					variant,
					title,
					hint: hint ?? (variant === "fullscreen" ? undefined : m.shell_contain_default_hint()),
					retry,
					close: out?.isClose ? undefined : close,
					closeLabel,
					recover: out,
				}}
			/>
		{/snippet}
	{/snippet}
</svelte:boundary>

<style>
	/* Keeps a sidebar's width where the parent is a row. */
	.column {
		display: flex;
		flex-direction: column;
		flex: 0 1 var(--sidebar-w);
		min-width: 0;
		height: 100%;
	}
	.titlebar {
		flex: none;
		height: calc(var(--title-pad) + var(--title-row));
	}
</style>
