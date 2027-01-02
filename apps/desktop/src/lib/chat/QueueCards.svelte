<!--
	Every message the agent has not read (§5), in the order it will: those on their way to the running turn, then the
	numbered ones that wait for its end, to edit, reorder, delete, or send now where the engine can be steered.
-->
<script lang="ts">
	import { ArrowDown, ArrowUp, CornerDownRight, Pencil, Trash2 } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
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

	const going = $derived(queue.filter((q) => q.going));
	const waiting = $derived(queue.filter((q) => !q.going));
	const change = (next: Queued[]) => onchange([...going, ...next]);
</script>

{#snippet words(q: Queued)}
	{@const said = cutFiles(q.text)}
	{#if q.from}<span class="who"
			><AgentLogo agent={q.from.engine ?? q.from.name} size={13} />{q.from.name}</span
		>{/if}
	{#if said.text || !said.files.length}<span class="text ca-selectable" title={said.text}
			>{said.text || m.chat_image()}</span
		>{/if}
	{#each chips(said.files) as file (file.path)}<FileChip {...file} />{/each}
{/snippet}

<section class="queue" aria-label={m.chat_queue_title()}>
	{#if going.length}
		<ul>
			{#each going as q (q.id)}
				<li class="going" data-going={q.going}>
					<CornerDownRight size={13} aria-hidden="true" />
					{@render words(q)}
					<span class="state" role="status"
						><i aria-hidden="true"></i>{q.going === "turn"
							? m.chat_queue_going()
							: m.chat_sent_sending()}</span
					>
				</li>
			{/each}
		</ul>
	{/if}
	{#if waiting.length}
		<div class="title">
			<span
				>{!paused
					? m.chat_queue_after({ count: waiting.length })
					: stopped
						? m.chat_finish_stopped_held({ count: waiting.length })
						: m.chat_finish_held({ count: waiting.length })}</span
			>
			{#if paused && onresume}<Button size="sm" variant="outlined" tone="neutral" onclick={onresume}
					>{m.chat_finish_send_held({ count: waiting.length })}</Button
				>{/if}
		</div>
		<ol>
			{#each waiting as q, i (q.id)}
				<li>
					<span class="place" aria-hidden="true">{i + 1}</span>
					{@render words(q)}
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
							onclick={() => change(moved(waiting, i, i - 1))}><ArrowUp size={13} /></button
						>
					{/if}
					{#if i < waiting.length - 1}
						<button
							type="button"
							aria-label={m.chat_move_down()}
							title={m.chat_move_down()}
							onclick={() => change(moved(waiting, i, i + 1))}><ArrowDown size={13} /></button
						>
					{/if}
					{#if !q.from}
						<button
							type="button"
							aria-label={m.common_action_edit()}
							title={m.common_action_edit()}
							onclick={() => onedit(q)}><Pencil size={13} /></button
						>
					{/if}
					<button
						type="button"
						aria-label={m.common_action_delete()}
						title={m.common_action_delete()}
						onclick={() => change(waiting.filter((x) => x.id !== q.id))}><Trash2 size={13} /></button
					>
				</li>
			{/each}
		</ol>
	{/if}
</section>

<style>
	.who {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		flex: none;
		font-weight: 600;
	}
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
	ol,
	ul {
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
	li.going {
		gap: 8px;
		border-style: solid;
		border-color: color-mix(in oklab, var(--chat-accent) 45%, transparent);
	}
	.going > :global(svg) {
		flex: none;
		color: var(--chat-accent);
	}
	.state {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding-right: 6px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.state i {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--chat-accent);
	}
	.place {
		flex: none;
		min-width: 14px;
		font-size: 11.5px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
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
