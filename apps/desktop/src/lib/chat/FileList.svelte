<!-- Files a call or a turn changed: paths with what happened to each and the lines added and removed. -->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { SvelteSet } from "svelte/reactivity";
	import { ChevronRight } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import type { FileDelta } from "./wire.ts";

	/** `unfold`: what a row opens in place; without it a row is only a line. */
	let { files, unfold }: { files: FileDelta[]; unfold?: Snippet<[FileDelta]> | undefined } = $props();
	const open = new SvelteSet<string>();
	let all = $state(false);
	const LIMIT = 6;
	const shown = $derived(all ? files : files.slice(0, LIMIT));
</script>

<ul>
	{#each shown as file (file.path)}
		<li>
			{#if unfold}
				<button
					type="button"
					class="row"
					aria-expanded={open.has(file.path)}
					onclick={() => open.delete(file.path) || open.add(file.path)}
				>
					{@render line(file)}
					<span class="chev" aria-hidden="true"><ChevronRight size={13} /></span>
				</button>
				{#if open.has(file.path)}{@render unfold(file)}{/if}
			{:else}
				<div class="row">{@render line(file)}</div>
			{/if}
		</li>
	{/each}
</ul>
{#if files.length > LIMIT && !all}
	<button type="button" class="more" onclick={() => (all = true)}
		>{m.chat_more_files({ count: files.length - LIMIT })}</button
	>
{/if}

{#snippet line(file: FileDelta)}
	<bdi class="path" title={file.path}>{file.path}</bdi>
	{#if file.op === "added"}<span class="tag">{m.chat_file_added()}</span>{/if}
	{#if file.op === "deleted"}<span class="tag">{m.chat_file_deleted()}</span>{/if}
	{#if file.op === "renamed"}<span class="tag">{m.chat_file_renamed()}</span>{/if}
	{#if file.added !== undefined}<span class="plus">+{formatNumber(file.added)}</span>{/if}
	{#if file.removed !== undefined}<span class="minus">−{formatNumber(file.removed)}</span>{/if}
{/snippet}

<style>
	.chev {
		align-self: center;
		flex: none;
		display: grid;
		color: var(--ca-text-secondary);
		transition: transform var(--dur-fast) var(--ease);
	}
	[aria-expanded="true"] .chev {
		transform: rotate(90deg);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		font-size: 12.5px;
	}
	.row {
		display: flex;
		width: 100%;
		border: 0;
		background: none;
		font: inherit;
		text-align: left;
		color: inherit;
		cursor: default;
		align-items: baseline;
		gap: 8px;
		min-width: 0;
		padding: 2px 0;
	}
	.path {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-family: var(--mono);
		color: var(--ca-text-primary);
	}
	.tag {
		flex: none;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.plus,
	.minus {
		flex: none;
		font-variant-numeric: tabular-nums;
		color: color-mix(in oklab, var(--ca-semantic-success) 75%, var(--ca-text-primary));
	}
	.minus {
		color: color-mix(in oklab, var(--ca-semantic-error) 75%, var(--ca-text-primary));
	}
	.more {
		padding: 2px 0;
		border: 0;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.more:hover {
		color: var(--ca-text-primary);
	}
</style>
