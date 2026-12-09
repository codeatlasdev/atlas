<!--
	The tool calls of a task as rows with a status: running, done, failed, each with how long it took. The same rows for
	every engine (a headless claude, codex or omp through its stream, a terminal agent through its hooks): hostd feeds
	them from one place (`crew_run`). A failed row and a running one never fold away; the finished ones before the
	latest few do, behind a button.
-->
<script lang="ts">
	import { Check, CircleAlert, LoaderCircle } from "@lucide/svelte";
	import type { ToolRow } from "#lib/crew/runEvents.ts";
	import { m } from "#lib/i18n/m.ts";
	import { fmtDuration } from "./runView.ts";

	let { rows }: { rows: ToolRow[] } = $props();

	/** The latest calls shown while the list is folded. */
	const LIVE_ROWS = 8;
	let all = $state(false);
	const shown = $derived(
		all || rows.length <= LIVE_ROWS
			? rows
			: rows.filter((r, i) => r.status !== "ok" || i >= rows.length - LIVE_ROWS),
	);
	const hidden = $derived(rows.length - shown.length);
	const label = (s: ToolRow["status"]) =>
		s === "running"
			? m.crew_run_tool_running()
			: s === "failed"
				? m.crew_chat_task_message_failed()
				: m.common_action_done();
</script>

{#if rows.length > 0}
	<section class="tools" aria-label={m.crew_run_tools_title()}>
		{#if hidden > 0}
			<button class="fold" onclick={() => (all = true)}>{m.crew_run_tools_earlier({ count: hidden })}</button>
		{:else if all && rows.length > LIVE_ROWS}
			<button class="fold" onclick={() => (all = false)}>{m.crew_run_tools_show_fewer()}</button>
		{/if}
		<ul>
			{#each shown as r (r.callId + ":" + r.startedAt + ":" + rows.indexOf(r))}
				<li data-status={r.status}>
					<span class="icon" aria-hidden="true">
						{#if r.status === "running"}<LoaderCircle size={12} class="spin" />
						{:else if r.status === "failed"}<CircleAlert size={12} />
						{:else}<Check size={12} />{/if}
					</span>
					<span class="tool">{r.tool}</span>
					{#if r.summary}<span class="summary" title={r.summary}>{r.summary}</span>{/if}
					{#if r.durationMs !== undefined}<span class="time">{fmtDuration(r.durationMs)}</span>{/if}
					<span class="sr-only">{label(r.status)}</span>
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
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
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
	li[data-status="failed"] .tool {
		color: inherit;
	}
	.summary {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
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
