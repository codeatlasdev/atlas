<!--
	The tool calls of a task as rows with a status: running, done, failed, each with how long it took. The same rows for
	every engine (a headless claude, codex or omp through its stream, a terminal agent through its hooks): hostd feeds
	them from one place (`crew_run`). A failed row and a running one never fold away; the finished ones before the
	latest few do, behind a button.
-->
<script lang="ts">
	import { Check, ChevronRight, CircleAlert, LoaderCircle } from "@lucide/svelte";
	import type { ToolRow } from "#lib/crew/runEvents.ts";
	import { stepPhrase } from "#lib/crew/stepPhrase.ts";
	import { m } from "#lib/i18n/m.ts";
	import { fmtDuration } from "./runView.ts";
	import { stepLines, type StepLine } from "./timeline.ts";

	let { rows, now = Date.now() }: { rows: ToolRow[]; now?: number } = $props();

	/** The latest lines shown while the list is folded. */
	const LIVE_ROWS = 8;
	let all = $state(false);
	/** The lines opened to the raw tool and the whole summary. */
	let open = $state<Set<string>>(new Set());
	const lines = $derived(stepLines(rows));
	const shown = $derived(
		all || lines.length <= LIVE_ROWS
			? lines
			: lines.filter((l, i) => status(l) !== "ok" || i >= lines.length - LIVE_ROWS),
	);
	const hidden = $derived(lines.length - shown.length);

	const status = (l: StepLine) => (l.kind === "row" ? l.row.status : l.status);
	const first = (l: StepLine) => (l.kind === "row" ? l.row : l.rows[0]);
	const keyOf = (l: StepLine) => {
		const r = first(l);
		return `${r.callId}:${r.startedAt}:${r.seq ?? 0}`;
	};
	const label = (l: StepLine) =>
		l.kind === "fold"
			? l.class === "read"
				? m.crew_live_read_files({ count: l.rows.length })
				: m.crew_live_searches({ count: l.rows.length })
			: stepPhrase(`${l.row.tool} ${l.row.summary ?? ""}`);
	/** How long the line took, or, while it runs, how long it has been going (ticks with `now`). */
	function time(l: StepLine): string | undefined {
		if (l.kind === "row") {
			const r = l.row;
			if (r.status === "running")
				return r.startedAt && now - r.startedAt >= 1000 ? fmtDuration(now - r.startedAt) : undefined;
			return r.durationMs !== undefined ? fmtDuration(r.durationMs) : undefined;
		}
		const ms = l.rows.reduce((n, r) => n + (r.durationMs ?? 0), 0);
		return l.status !== "running" && ms > 0 ? fmtDuration(ms) : undefined;
	}
	const statusText = (s: ToolRow["status"]) =>
		s === "running"
			? m.crew_run_tool_running()
			: s === "failed"
				? m.crew_chat_task_message_failed()
				: m.common_action_done();
	function toggle(key: string) {
		const next = new Set(open);
		if (!next.delete(key)) next.add(key);
		open = next;
	}
</script>

{#if rows.length > 0}
	<section class="tools" aria-label={m.crew_run_tools_title()}>
		{#if hidden > 0}
			<button class="fold" onclick={() => (all = true)}>{m.crew_run_tools_earlier({ count: hidden })}</button>
		{:else if all && lines.length > LIVE_ROWS}
			<button class="fold" onclick={() => (all = false)}>{m.crew_run_tools_show_fewer()}</button>
		{/if}
		<ul>
			{#each shown as l (keyOf(l))}
				{@const key = keyOf(l)}
				{@const isOpen = open.has(key)}
				{@const t = time(l)}
				<li data-status={status(l)}>
					<button class="head" aria-expanded={isOpen} onclick={() => toggle(key)}>
						<span class="icon" aria-hidden="true">
							{#if status(l) === "running"}<LoaderCircle size={12} class="spin" />
							{:else if status(l) === "failed"}<CircleAlert size={12} />
							{:else}<Check size={12} />{/if}
						</span>
						<span class="what">{label(l)}</span>
						{#if t}<span class="time">{t}</span>{/if}
						<span class="sr-only">{statusText(status(l))}</span>
						<ChevronRight size={12} class={isOpen ? "chev turned" : "chev"} aria-hidden="true" />
					</button>
					{#if isOpen}
						<div class="raw">
							{#each l.kind === "row" ? [l.row] : l.rows as r (r.callId + ":" + r.startedAt + ":" + (r.seq ?? 0))}
								<div class="raw-row">
									<code class="tool">{r.tool}</code>
									{#if r.summary}<span class="summary">{r.summary}</span>{/if}
								</div>
							{/each}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	.tools {
		width: min(420px, 100%);
		box-sizing: border-box;
		margin: 8px 0 6px;
		padding: 8px 12px;
		border-radius: 14px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-outline-subtle);
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 5px;
	}
	li {
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.head {
		all: unset;
		box-sizing: border-box;
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		min-width: 0;
		cursor: pointer;
		border-radius: 6px;
	}
	.head:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.what {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--ca-text-primary);
	}
	li[data-status="failed"] .what {
		color: inherit;
	}
	.head :global(.chev) {
		flex: none;
		opacity: 0.5;
		transition: transform 120ms;
	}
	.head :global(.chev.turned) {
		transform: rotate(90deg);
	}
	.raw {
		margin: 4px 0 2px 26px;
		display: flex;
		flex-direction: column;
		gap: 3px;
		min-width: 0;
	}
	.raw-row {
		display: flex;
		gap: 8px;
		min-width: 0;
		align-items: baseline;
	}
	li[data-status="failed"] {
		color: var(--ca-semantic-error, #e03131);
	}
	.icon {
		flex: none;
		display: inline-grid;
		place-items: center;
		width: 18px;
		height: 18px;
		border-radius: 50%;
		color: var(--ca-semantic-success);
		background: color-mix(in oklab, var(--ca-semantic-success) 16%, transparent);
	}
	li[data-status="running"] .icon {
		color: var(--crew, var(--ca-brand-main));
		background: color-mix(in oklab, var(--crew, var(--ca-brand-main)) 22%, transparent);
	}
	li[data-status="failed"] .icon {
		color: var(--ca-semantic-error, #e03131);
		background: color-mix(in oklab, var(--ca-semantic-error, #e03131) 16%, transparent);
	}
	.icon :global(.spin) {
		animation: spin 1s linear infinite;
	}
	@keyframes spin {
		to {
			transform: rotate(360deg);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.icon :global(.spin) {
			animation: none;
		}
	}
	.tool {
		flex: none;
		font-family: var(--ca-font-mono, monospace);
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.summary {
		min-width: 0;
		overflow-wrap: anywhere;
		white-space: pre-wrap;
		font-family: var(--ca-font-mono, monospace);
		font-size: 11.5px;
	}
	.time {
		flex: none;
		font-variant-numeric: tabular-nums;
	}
	.fold {
		all: unset;
		align-self: flex-start;
		cursor: pointer;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.fold:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
		border-radius: 4px;
	}
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip: rect(0 0 0 0);
		white-space: nowrap;
	}
</style>
