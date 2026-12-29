<!-- One file of the result card, unfolded: the turn's own change, else the file against git now; it says which. -->
<script lang="ts">
	import { untrack } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import Lines from "./Lines.svelte";
	import type { FinishPlace } from "./finishPlace.ts";
	import type { ToolItem } from "./model.ts";
	import { gitLines, turnDiff } from "./turnDiff.ts";
	import type { FileDelta } from "./wire.ts";

	let { file, calls, place }: { file: FileDelta; calls: ToolItem[]; place: FinishPlace | undefined } =
		$props();

	const LIMIT = 200;
	const turn = $derived(turnDiff(calls, file.path, file.op === "added"));
	/** Asked once, when the turn does not hold the change. */
	const git = untrack(() => (turn ? undefined : place?.diff(file.path)));
</script>

{#snippet shown(lines: string[])}
	<Lines lines={lines.slice(0, LIMIT)} />
	{#if lines.length > LIMIT}<p>{m.chat_finish_more_lines({ count: lines.length - LIMIT })}</p>{/if}
{/snippet}

<div class="change">
	{#if turn}
		<p>{m.chat_finish_this_turn()}</p>
		{@render shown(turn)}
	{:else if git}
		{#await git}
			<p>{m.common_state_loading()}</p>
		{:then files}
			{#if !files.length}
				<p>{m.chat_finish_gone()}</p>
			{:else}
				<p>{m.chat_finish_now()}</p>
				{#if files.some((f) => f.binary)}<p>{m.chat_finish_binary()}</p>{:else}{@render shown(
						gitLines(files),
					)}{/if}
			{/if}
		{:catch}
			<p>{m.chat_finish_no_diff()}</p>
		{/await}
	{:else}
		<p>{m.chat_finish_no_diff()}</p>
	{/if}
	{#if place && file.op !== "deleted"}
		<Button size="sm" variant="ghost" tone="neutral" onclick={() => place.openFile(file.path)}
			>{m.chat_finish_open_file()}</Button
		>
	{/if}
</div>

<style>
	.change {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		padding: 2px 0 6px;
		min-width: 0;
	}
	.change :global(.lines) {
		align-self: stretch;
		max-height: 320px;
		overflow: auto;
	}
	p {
		margin: 0;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
