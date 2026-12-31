<!-- Messages waiting to be read: edit, reorder, delete, and send now only where the engine can be steered (§5). -->
<script lang="ts">
	import { ArrowDown, ArrowUp, Pencil, Trash2 } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import FileChip from "./FileChip.svelte";
	import { chips, cutFiles } from "./files.ts";
	import type { Queued } from "./queue.ts";
	import { moved } from "./queue.ts";

	let {
		queue,
		paused = false,
		stopped = false,
		onchange,
		onsendnow,
		onresume,
		onedit,
	}: {
		queue: Queued[];
		/** The last turn failed or was stopped: nothing is sent until the person says so. */
		paused?: boolean;
		/** The person stopped the last turn. */
		stopped?: boolean | undefined;
		onchange: (queue: Queued[]) => void;
		onsendnow?: ((q: Queued) => void) | undefined;
		onresume?: (() => void) | undefined;
		onedit: (q: Queued) => void;
	} = $props();
</script>

<section class="queue" aria-label={m.chat_queue_title()}>
	<div class="title">
		<span
			>{!paused
				? m.chat_queue_title()
				: stopped
					? m.chat_finish_stopped_held({ count: queue.length })
					: m.chat_finish_held({ count: queue.length })}</span
		>
		{#if paused && onresume}<Button size="sm" variant="outlined" tone="neutral" onclick={onresume}
				>{m.chat_finish_send_held({ count: queue.length })}</Button
			>{/if}
	</div>
	<ol>
		{#each queue as q, i (q.id)}
			{@const said = cutFiles(q.text)}
			<li>
				<span class="text ca-selectable">{said.text}</span>
				{#each chips(said.files) as file (file.path)}<FileChip {...file} />{/each}
				{#if onsendnow && !paused}
					<Button size="sm" variant="ghost" tone="neutral" onclick={() => onsendnow(q)}
						>{m.chat_send_now()}</Button
					>
				{/if}
				{#if i > 0}
					<button
						type="button"
						aria-label={m.chat_move_up()}
						title={m.chat_move_up()}
						onclick={() => onchange(moved(queue, i, i - 1))}><ArrowUp size={13} /></button
					>
				{/if}
				{#if i < queue.length - 1}
					<button
						type="button"
						aria-label={m.chat_move_down()}
						title={m.chat_move_down()}
						onclick={() => onchange(moved(queue, i, i + 1))}><ArrowDown size={13} /></button
					>
				{/if}
				<button
					type="button"
					aria-label={m.common_action_edit()}
					title={m.common_action_edit()}
					onclick={() => onedit(q)}><Pencil size={13} /></button
				>
				<button
					type="button"
					aria-label={m.common_action_delete()}
					title={m.common_action_delete()}
					onclick={() => onchange(queue.filter((x) => x.id !== q.id))}><Trash2 size={13} /></button
				>
			</li>
		{/each}
	</ol>
</section>

<style>
	.queue {
		display: flex;
		flex-direction: column;
		gap: 4px;
		max-height: 30vh;
		overflow-y: auto;
	}
	.title {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	ol {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 4px;
		min-width: 0;
		padding: 4px 6px 4px 12px;
		border: 0.5px dashed var(--ca-outline-subtle);
		border-radius: 10px;
		background: var(--ca-surface-raised);
		font-size: 13px;
	}
	.text {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	button {
		flex: none;
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
