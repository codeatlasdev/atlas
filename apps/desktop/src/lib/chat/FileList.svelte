<!-- Files a call or a turn changed: paths with what happened to each and the lines added and removed. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import type { FileDelta } from "./wire.ts";

	let { files }: { files: FileDelta[] } = $props();
	let all = $state(false);
	const LIMIT = 6;
	const shown = $derived(all ? files : files.slice(0, LIMIT));
</script>

<ul>
	{#each shown as file (file.path)}
		<li>
			<bdi class="path" title={file.path}>{file.path}</bdi>
			{#if file.op === "added"}<span class="tag">{m.chat_file_added()}</span>{/if}
			{#if file.op === "deleted"}<span class="tag">{m.chat_file_deleted()}</span>{/if}
			{#if file.op === "renamed"}<span class="tag">{m.chat_file_renamed()}</span>{/if}
			{#if file.added !== undefined}<span class="plus">+{formatNumber(file.added)}</span>{/if}
			{#if file.removed !== undefined}<span class="minus">−{formatNumber(file.removed)}</span>{/if}
		</li>
	{/each}
</ul>
{#if files.length > LIMIT && !all}
	<button type="button" class="more" onclick={() => (all = true)}
		>{m.chat_more_files({ count: files.length - LIMIT })}</button
	>
{/if}

<style>
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		font-size: 12.5px;
	}
	li {
		display: flex;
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
