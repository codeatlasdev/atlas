<!--
	What came out of a turn that changed something: its files, each unfolding its change, the checks that ran, and on
	the newest turn the services that run and the ways on (review, commit).
-->
<script lang="ts">
	import { CircleCheck, CircleDashed, CircleX } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import FileChange from "./FileChange.svelte";
	import FileList from "./FileList.svelte";
	import { finishPlace } from "./finishPlace.ts";
	import type { Block } from "./view.ts";

	let { block, turn }: { block: Extract<Block, { kind: "files" }>; turn: string } = $props();

	const place = finishPlace();
	const latest = $derived(place?.latest(turn) ?? false);
	const services = $derived(latest ? place!.services() : []);
	const ICONS = { passed: CircleCheck, failed: CircleX, unknown: CircleDashed };
	const results = {
		passed: () => m.chat_finish_passed(),
		failed: () => m.chat_failed(),
		unknown: () => m.chat_call_unknown(),
	};
</script>

<section class="result" aria-label={m.chat_files_title()}>
	{#if block.total.count > 1}<div class="title">
			<span>{m.chat_files({ count: block.total.count })}</span>
			{#if block.total.added || block.total.removed}
				<span class="plus">+{formatNumber(block.total.added)}</span>
				<span class="minus">−{formatNumber(block.total.removed)}</span>
			{/if}
		</div>{/if}
	<FileList files={block.files}>
		{#snippet unfold(file)}<FileChange {file} calls={block.calls} {place} />{/snippet}
	</FileList>
	<ul class="checks" aria-label={m.chat_finish_checks()}>
		{#each block.checks as check (check.command)}
			{@const Icon = ICONS[check.result]}
			<li data-result={check.result}>
				<span class="icon" aria-hidden="true"><Icon size={13} /></span>
				<bdi class="command" title={check.command}>{check.command}</bdi>
				<span class="verdict">{results[check.result]()}</span>
			</li>
		{:else}
			<li class="none">{m.chat_finish_no_checks()}</li>
		{/each}
	</ul>
	{#if services.length}
		<div class="row">
			{#each services as s (s.name)}
				<button type="button" class="url" title={s.url} onclick={() => place!.open(s.url)}
					><b>{s.name}</b> <span>{s.url}</span></button
				>
			{/each}
		</div>
	{/if}
	{#if latest}
		<div class="row">
			<Button size="sm" variant="outlined" tone="neutral" onclick={place!.review}
				>{m.chat_finish_review()}</Button
			>
			<Button size="sm" variant="ghost" tone="neutral" onclick={place!.commit}
				>{m.chat_finish_commit()}</Button
			>
		</div>
	{/if}
</section>

<style>
	.result {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		background: var(--ca-surface-raised);
		min-width: 0;
	}
	.title {
		display: flex;
		gap: 8px;
		font-size: 12.5px;
		font-weight: 500;
		font-variant-numeric: tabular-nums;
	}
	.plus {
		color: color-mix(in oklab, var(--ca-semantic-success) 75%, var(--ca-text-primary));
	}
	.minus {
		color: color-mix(in oklab, var(--ca-semantic-error) 75%, var(--ca-text-primary));
	}
	.checks {
		list-style: none;
		margin: 0;
		padding: 6px 0 0;
		border-top: 0.5px solid var(--ca-outline-subtle);
		font-size: 12.5px;
	}
	li {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		padding: 1px 0;
	}
	.icon {
		flex: none;
		display: grid;
		color: var(--ca-text-secondary);
	}
	[data-result="passed"] .icon {
		color: var(--ca-semantic-success);
	}
	[data-result="failed"] :is(.icon, .verdict) {
		color: var(--ca-semantic-error);
	}
	.command {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-family: var(--mono);
	}
	.verdict {
		flex: none;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.none {
		color: var(--ca-text-secondary);
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		min-width: 0;
	}
	.url {
		display: flex;
		gap: 6px;
		min-width: 0;
		max-width: 100%;
		padding: 2px 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.url span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
</style>
