<!-- One finished call: what it did and on what; opens to the whole command, how long it took and the files (T4). -->
<script lang="ts">
	import { ChevronRight, CircleX, FileText, Globe, Pencil, Search, Terminal, Wrench } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { fmtDuration } from "#lib/crew/run/runView.ts";
	import FileList from "./FileList.svelte";
	import Lines from "./Lines.svelte";
	import type { ToolItem } from "./model.ts";
	import { categoryOf, previewOf } from "./tools.ts";
	import { callText } from "./words.ts";

	let { call, open, ontoggle }: { call: ToolItem; open: boolean; ontoggle: () => void } = $props();

	const ICONS = { read: FileText, edit: Pencil, run: Terminal, search: Search, web: Globe, other: Wrench };
	const Icon = $derived(call.status === "failed" ? CircleX : ICONS[categoryOf(call.tool, call.verb)]);
	const added = $derived(call.files.reduce((n, f) => n + (f.added ?? 0), 0));
	const preview = $derived(
		open ? previewOf({ tool: call.tool, ...(call.input ? { input: call.input } : {}) }) : [],
	);
	const removed = $derived(call.files.reduce((n, f) => n + (f.removed ?? 0), 0));
</script>

<div class="call" data-status={call.status}>
	<button type="button" class="line" aria-expanded={open} title={call.full} onclick={ontoggle}>
		<span class="icon" aria-hidden="true"><Icon size={14} /></span>
		<span class="text">{callText(call)}</span>
		{#if call.status === "failed"}<span class="bad">{m.chat_failed()}</span>{/if}
		{#if call.status === "cut"}<span class="side">{m.chat_call_cut()}</span>{/if}
		{#if call.status === "stopped"}<span class="side">{m.chat_stopped()}</span>{/if}
		{#if call.status === "unknown"}<span class="side">{m.chat_call_unknown()}</span>{/if}
		{#if added || removed}<span class="side"
				><span class="plus">+{added}</span> <span class="minus">−{removed}</span></span
			>{/if}
		<span class="chev" class:open aria-hidden="true"><ChevronRight size={13} /></span>
	</button>
	{#if open}
		<div class="detail">
			{#if call.summary}<pre class="ca-selectable">{call.summary}</pre>{/if}
			<div class="meta">{call.tool}{call.ms === undefined ? "" : ` · ${fmtDuration(call.ms)}`}</div>
			{#if preview.length}<Lines lines={preview} />{/if}
			{#if call.output}<pre class="ca-selectable output">{call.output}</pre>{/if}
			{#if call.files.length}<FileList files={call.files} />{/if}
		</div>
	{/if}
</div>

<style>
	.line {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 3px 0;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		text-align: left;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.line:hover {
		color: var(--ca-text-primary);
	}
	.icon {
		flex: none;
		display: grid;
		place-items: center;
		width: 16px;
		position: relative;
		top: 0.375px;
	}
	.text {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.bad,
	.side {
		flex: none;
		font-size: 12px;
	}
	.bad,
	.call[data-status="failed"] .icon {
		color: var(--ca-semantic-error);
	}
	.plus {
		color: color-mix(in oklab, var(--ca-semantic-success) 75%, var(--ca-text-primary));
	}
	.minus {
		color: color-mix(in oklab, var(--ca-semantic-error) 75%, var(--ca-text-primary));
	}
	.chev {
		position: relative;
		top: 0.375px;
		flex: none;
		display: grid;
		opacity: 0.6;
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open {
		transform: rotate(90deg);
	}
	.detail {
		margin: 2px 0 6px 26px;
	}
	pre {
		margin: 0 0 4px;
		padding: 8px 10px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		font-family: var(--mono);
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.output {
		max-height: 200px;
		overflow: auto;
	}
	.meta {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
