<script lang="ts">
	/**
	 * One error surface for the whole app. `pane` fills the view that crashed and leaves the rest
	 * of the window alone; `fullscreen` replaces a route; `dialog` is the same body without the
	 * outer frame (inside a Dialog); `bar` is one line in a header; `overlay` floats in a corner, for a crashed dialog.
	 * Actions are opt-in: pass only the ones that make sense.
	 */
	import { Button } from "@codeatlasdev/ui";
	import {
		Bug,
		Check,
		ChevronRight,
		Copy,
		FileText,
		Lightbulb,
		MessageCircleQuestion,
		OctagonAlert,
		RotateCcw,
		Sparkles,
		Wrench,
		X,
	} from "@lucide/svelte";
	import { onMount, untrack } from "svelte";
	import { api } from "#lib/api.ts";
	import { launchAgent } from "./agent.ts";
	import {
		aiDiagnosePrompt,
		aiFixPrompt,
		aiIssuePrompt,
		causeHint,
		detailsText,
		issueUrl,
		markdownReport,
		withFingerprint,
		type ErrorReport,
	} from "./report.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import Art from "#lib/art/Art.svelte";
	// Type only: the lookup and the "already reported" card load when "Report issue" is pressed (startup bundle budget).
	import type { FoundIssue } from "./issueLookup.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		report,
		variant = "pane",
		title,
		hint,
		retry,
		retryLabel,
		close,
		closeLabel,
		recover,
	}: {
		report: ErrorReport;
		variant?: "pane" | "fullscreen" | "dialog" | "bar" | "overlay";
		title?: string;
		/** One calm sentence on what still works / what to do. */
		hint?: string;
		retry?: () => void;
		retryLabel?: string;
		close?: () => void;
		closeLabel?: string;
		/** Offered first: the way out after Retry led to the same error. */
		recover?: { label?: string; layout?: boolean; isClose?: boolean; run: () => void };
	} = $props();

	// The dialog is opened from a "Details" button: the technical part is what was asked for.
	let open = $state(untrack(() => variant === "dialog"));
	/** A header has room for one line until asked for more. */
	let unfolded = $state(false);
	const folded = $derived(variant === "bar" && !unfolded);
	/** Which copy button was last pressed (for its "Copied" tick). */
	let copied = $state<string | null>(null);
	let actions = $state<HTMLElement | null>(null);
	let aiOpen = $state(false);
	// The duplicate-key case is worded here: it is for the screen, and report.ts is in the startup chunks.
	const hintCause = $derived(
		/each_key_(duplicate|volatile)/.test(report.message)
			? { title: m.errors_cause_list_title(), detail: m.errors_cause_list_detail() }
			: causeHint(report),
	);
	/** "Report issue" is looking for an issue with this error's fingerprint. */
	let searching = $state(false);
	/** The report with its fingerprint, which loads on first use (startup bundle budget): what every action files. */
	let withFp = $state<ErrorReport | null>(null);
	const filed = $derived(withFp ?? report);
	$effect(() => {
		const r = report;
		withFp = null;
		void withFingerprint(r).then((f) => r === report && (withFp = f));
	});
	/** An open issue already has it: offer to add to that one before a new one (#320). */
	let existing = $state<FoundIssue | null>(null);

	/** Each AI action: copy a ready prompt, or hand it straight to an agent when one can be launched. */
	const ai = $derived([
		{
			id: "fix",
			icon: Wrench,
			label: m.errors_panel_fix_it(),
			hint: m.errors_panel_fix_it_hint(),
			prompt: () => aiFixPrompt(filed),
		},
		{
			id: "issue",
			icon: Bug,
			label: m.errors_panel_file_issue(),
			hint: m.errors_panel_file_issue_hint(),
			prompt: () => aiIssuePrompt(filed),
		},
		{
			id: "explain",
			icon: MessageCircleQuestion,
			label: m.errors_panel_explain(),
			hint: m.errors_panel_explain_hint(),
			prompt: () => aiDiagnosePrompt(filed),
		},
	]);

	// Fullscreen and the dialog have nothing else to focus: land on the primary action (rings only show in
	// keyboard mode, app.css). A crashed pane must not steal focus from wherever the person is working.
	onMount(() => {
		if (variant === "fullscreen" || variant === "dialog")
			actions?.querySelector("button")?.focus({ preventScroll: true });
	});

	async function copyText(id: string, text: string) {
		await navigator.clipboard.writeText(text);
		copied = id;
		window.setTimeout(() => copied === id && (copied = null), 1600);
	}

	/** Look for an open issue with this fingerprint first; the new-issue form opens when there is none or the search fails. */
	async function reportIssue() {
		searching = true;
		const found = await import("./issueLookup.ts").then((l) => l.findExisting(filed)).catch(() => null);
		searching = false;
		if (found?.kind === "found") existing = found;
		else await api.openUrl(issueUrl(filed));
	}

	/** GitHub has no link that prefills a comment: copy the report, open the issue, the person pastes it. */
	async function meToo(issue: FoundIssue) {
		await copyText("meToo", markdownReport(filed));
		await api.openUrl((await import("./issueLookup.ts")).meTooUrl(issue));
	}

	/** Open an agent terminal with the prompt when there is a worktree to run it in; always copy as well. */
	async function runAi(a: (typeof ai)[number]) {
		const text = a.prompt();
		await copyText(a.id, text);
		aiOpen = false;
		await launchAgent(text);
	}

	const meta = $derived(
		[
			[m.errors_panel_detail_where(), report.kind ? `${report.where} · ${report.kind}` : report.where],
			[m.errors_panel_detail_file(), report.file],
			["Atlas", report.version],
			[m.errors_panel_detail_system(), [report.context?.os, report.context?.arch].filter(Boolean).join(" ")],
			[m.settings_host_name(), report.context?.hostVersion],
		].filter((r): r is [string, string] => !!r[1]),
	);
	const full = $derived(variant === "fullscreen");
	const heading = $derived(
		title ?? (full ? m.errors_route_title() : m.shell_app_page_this_view_hit_an_error()),
	);
	const calm = $derived(hint ?? (full ? m.errors_route_hint() : undefined));
	const closeText = $derived(
		closeLabel ?? (full ? m.errors_panel_reload_window() : m.errors_panel_close_tab()),
	);
	const recoverText = $derived(
		recover?.label ??
			(recover?.layout
				? m.errors_panel_reset_layout()
				: recover?.isClose
					? closeText
					: m.errors_panel_reload_window()),
	);
</script>

<div
	class="wrap {variant}"
	role="alert"
	aria-labelledby="ep-title"
	data-native-cover={variant === "overlay" ? "cut" : variant === "fullscreen" ? "" : undefined}
>
	{#if folded}
		<div class="line">
			<span class="icon" aria-hidden="true"><OctagonAlert size={14} strokeWidth={1.75} /></span>
			<h2 id="ep-title">{heading}</h2>
			<Button size="sm" variant="filled" onclick={recover?.run ?? retry}>
				{recover ? recoverText : m.common_action_retry()}
			</Button>
			<Button size="sm" variant="ghost" onclick={() => (unfolded = true)}>{m.common_details()}</Button>
		</div>
	{:else}
		<div class="card">
			<div class="top">
				{#if variant === "pane" || variant === "fullscreen"}
					<span class="art"><Art scene="tab-crashed" size="sm" /></span>
				{:else}
					<span class="icon" aria-hidden="true"><OctagonAlert size={18} strokeWidth={1.75} /></span>
				{/if}
				<div class="head">
					<h2 id="ep-title">{heading}</h2>
					{#if calm}<p class="hint">{calm}</p>{/if}
					{#if retry}<p class="hint">{recover ? m.errors_panel_next_again() : m.errors_panel_next()}</p>{/if}
				</div>
			</div>

			<div class="actions" bind:this={actions}>
				{#if recover}
					<Button size="sm" variant="filled" onclick={recover.run}>{recoverText}</Button>
				{/if}
				{#if retry}
					<Button size="sm" variant={recover ? "glass" : "filled"} onclick={retry}>
						{#snippet leading()}<RotateCcw size={13} />{/snippet}
						{retryLabel ?? m.common_action_retry()}
					</Button>
				{/if}
				{#if close}
					<Button size="sm" variant={retry || recover ? "glass" : "filled"} onclick={close}>
						{#snippet leading()}<X size={13} />{/snippet}
						{closeText}
					</Button>
				{/if}
				<Button size="sm" variant="ghost" onclick={() => (aiOpen = !aiOpen)} aria-expanded={aiOpen}>
					{#snippet leading()}<Sparkles size={13} />{/snippet}
					{m.errors_panel_ask_ai()}
				</Button>
				<Button size="sm" variant="ghost" onclick={() => copyText("details", detailsText(filed))}>
					{#snippet leading()}{#if copied === "details"}<Check size={13} />{:else}<Copy
								size={13}
							/>{/if}{/snippet}
					{copied === "details" ? m.errors_panel_copied() : m.errors_panel_copy_details()}
				</Button>
				<Button size="sm" variant="ghost" disabled={searching} onclick={reportIssue}>
					{#snippet leading()}<Bug size={13} />{/snippet}
					{searching ? m.errors_panel_searching() : m.errors_panel_report_issue()}
				</Button>
			</div>

			{#if existing}
				{@const issue = existing}
				<Lazy
					load={() => import("./ExistingIssue.svelte")}
					props={{ issue, meToo: () => meToo(issue), reportNew: () => api.openUrl(issueUrl(filed)) }}
				/>
			{/if}

			{#if hintCause}
				<div class="cause" role="note">
					<span class="bulb" aria-hidden="true"><Lightbulb size={14} /></span>
					<div>
						<b>{hintCause.title}</b>
						<p>{hintCause.detail}</p>
					</div>
				</div>
			{/if}

			{#if aiOpen}
				<div class="ai" role="group" aria-label={m.errors_panel_ask_ai()}>
					<p class="ai-note">
						{m.errors_panel_ai_note()}
					</p>
					{#each ai as a (a.id)}
						<button class="ai-row" onclick={() => runAi(a)}>
							<span class="ai-ico" aria-hidden="true"><a.icon size={14} /></span>
							<span class="ai-text">
								<b>{a.label}</b>
								<span>{a.hint}</span>
							</span>
							<span class="ai-tick">
								{#if copied === a.id}<Check size={13} />{:else}<Copy size={12} />{/if}
							</span>
						</button>
					{/each}
					<button class="ai-row" onclick={() => copyText("md", markdownReport(filed))}>
						<span class="ai-ico" aria-hidden="true"><FileText size={14} /></span>
						<span class="ai-text">
							<b>{m.errors_panel_copy_markdown()}</b>
							<span>{m.errors_panel_copy_markdown_hint()}</span>
						</span>
						<span class="ai-tick">
							{#if copied === "md"}<Check size={13} />{:else}<Copy size={12} />{/if}
						</span>
					</button>
				</div>
			{/if}

			<div class="more">
				<button class="toggle" aria-expanded={open} aria-controls="ep-details" onclick={() => (open = !open)}>
					<span class="chev" class:open><ChevronRight size={12} /></span>
					{m.common_details()}
				</button>
				{#if open}
					<div id="ep-details" class="details ca-selectable">
						<pre class="msg">{report.message}</pre>
						<dl>
							{#each meta as [k, v] (k)}
								<dt>{k}</dt>
								<dd>{v}</dd>
							{/each}
						</dl>
						{#if report.context?.breadcrumbs.length}
							<div class="crumbs">
								<span class="cap">{m.errors_panel_breadcrumbs()}</span>
								<ol>
									{#each report.context.breadcrumbs.slice(-8) as b, i (i)}
										<li>{b.text}</li>
									{/each}
								</ol>
							</div>
						{/if}
						{#if report.stack}<pre class="stack">{report.stack}</pre>{/if}
					</div>
				{/if}
			</div>
		</div>
	{/if}
</div>

<style>
	.art {
		flex: none;
		width: 56px;
	}
	.wrap {
		flex: 1;
		min-width: 0;
		min-height: 0;
		/* The card centres with auto margins: centring by alignment overflows upwards in a small box, over the
		   window controls. */
		display: flex;
		padding: 12px;
		overflow: auto;
		container-type: inline-size;
		color: var(--ca-text-primary);
	}
	.wrap.fullscreen {
		position: fixed;
		inset: 0;
		z-index: 2000;
		padding: 40px;
		background: var(--ca-surface-base);
	}
	.wrap.dialog {
		padding: 0;
		overflow: visible;
		align-items: stretch;
	}
	.card {
		margin: auto;
		width: 100%;
		min-width: 0;
		max-width: 520px;
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
	.fullscreen .card {
		max-width: 560px;
		gap: 18px;
	}
	.pane .card {
		padding: 20px;
		border-radius: 12px;
		background: var(--ca-surface-raised);
		box-shadow:
			0 0 0 0.5px color-mix(in oklab, var(--ca-semantic-error) 32%, var(--ca-outline-subtle)),
			var(--ca-shadow-xs, 0 1px 2px rgb(0 0 0 / 0.08));
		animation: rise var(--dur) var(--ease) both;
	}
	.wrap.bar {
		flex: none;
		padding: 0 12px;
		overflow: visible;
		container-type: normal;
	}
	.bar .card {
		margin: 8px 0;
	}
	.line {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		min-height: var(--title-row);
	}
	.line h2 {
		flex: 1;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.wrap.overlay {
		position: fixed;
		right: 16px;
		bottom: 16px;
		z-index: 1900;
		width: min(440px, calc(100vw - 32px));
		max-height: calc(100vh - 120px);
		padding: 0;
		border-radius: 12px;
		background: var(--ca-surface-raised);
	}
	.overlay .card {
		padding: 16px;
		box-shadow: 0 0 0 0.5px var(--ca-outline-subtle);
	}
	/* A sidebar's width: less frame, more card. */
	@container (max-width: 340px) {
		.pane .card {
			padding: 12px;
		}
		.top .icon {
			display: none;
		}
	}
	.top {
		display: flex;
		align-items: flex-start;
		gap: 12px;
	}
	.icon {
		flex: none;
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
		border-radius: 9px;
		color: var(--ca-semantic-error);
		background: color-mix(in oklab, var(--ca-semantic-error) 12%, transparent);
	}
	.fullscreen .icon {
		width: 40px;
		height: 40px;
		border-radius: 11px;
	}
	.head {
		min-width: 0;
		padding-top: 1px;
	}
	h2 {
		margin: 0;
		font-size: 14px;
		font-weight: 600;
		line-height: 1.3;
		letter-spacing: -0.005em;
	}
	.fullscreen h2 {
		font-size: 18px;
		letter-spacing: -0.012em;
	}
	.hint {
		margin: 3px 0 0;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.fullscreen .hint {
		font-size: 13.5px;
	}
	.msg {
		margin: 0;
		padding: 9px 11px;
		max-height: 112px;
		overflow: auto;
		border-radius: 8px;
		font: 11.5px/1.5 var(--mono);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-text-primary) 5%, transparent);
		user-select: text;
		-webkit-user-select: text;
		cursor: text;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
	}
	.more {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.toggle {
		align-self: flex-start;
		display: inline-flex;
		align-items: center;
		gap: 4px;
		margin-left: -2px;
		padding: 2px 4px 2px 2px;
		border: 0;
		border-radius: 5px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.toggle:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.chev {
		display: inline-flex;
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open {
		transform: rotate(90deg);
	}
	.details {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 10px 12px;
		border-radius: 8px;
		box-shadow: inset 0 0 0 0.5px var(--ca-outline-subtle);
		user-select: text;
		-webkit-user-select: text;
		cursor: text;
	}
	dl {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 3px 14px;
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
		font-family: var(--mono);
		font-size: 11.5px;
	}
	.stack {
		margin: 0;
		padding-top: 10px;
		border-top: 0.5px solid var(--ca-outline-subtle);
		max-height: 168px;
		overflow: auto;
		font: 11px/1.55 var(--mono);
		color: var(--ca-text-secondary);
		white-space: pre;
	}
	.cause {
		display: flex;
		gap: 9px;
		padding: 10px 12px;
		border-radius: 9px;
		font-size: 12.5px;
		line-height: 1.45;
		background: color-mix(in oklab, var(--ca-semantic-warning, #e0a030) 10%, transparent);
		box-shadow: inset 0 0 0 0.5px color-mix(in oklab, var(--ca-semantic-warning, #e0a030) 30%, transparent);
	}
	.cause p {
		margin: 2px 0 0;
		color: var(--ca-text-secondary);
	}
	.bulb {
		flex: none;
		padding-top: 1px;
		color: var(--ca-semantic-warning, #e0a030);
	}
	.ai {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 6px;
		border-radius: 10px;
		box-shadow: inset 0 0 0 0.5px var(--ca-outline-subtle);
		animation: rise var(--dur) var(--ease) both;
	}
	.ai-note {
		margin: 2px 6px 6px;
		font-size: 11.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.ai-row {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 7px 8px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		text-align: left;
		color: var(--ca-text-primary);
	}
	.ai-row:hover {
		background: var(--ca-action-hover);
	}
	.ai-ico {
		flex: none;
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		border-radius: 6px;
		color: var(--ca-accent, currentColor);
		background: color-mix(in oklab, var(--ca-text-primary) 6%, transparent);
	}
	.ai-text {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
	}
	.ai-text b {
		font-size: 12.5px;
		font-weight: 550;
	}
	.ai-text span {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.ai-tick {
		flex: none;
		color: var(--ca-text-tertiary, var(--ca-text-secondary));
	}
	.crumbs .cap {
		font-size: 11px;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		color: var(--ca-text-secondary);
	}
	.crumbs ol {
		margin: 4px 0 0;
		padding-left: 16px;
		font: 11px/1.55 var(--mono);
		color: var(--ca-text-secondary);
	}
	@keyframes rise {
		from {
			opacity: 0;
			transform: translateY(4px);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.pane .card {
			animation: none;
		}
		.chev {
			transition: none;
		}
	}
</style>
