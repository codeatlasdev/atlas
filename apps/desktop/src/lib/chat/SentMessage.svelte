<!--
	What the person sent, with its delivery said under it (contract §5). A long message opens in place; whether it is
	long is decided from the text, so nothing jumps after it is measured.
-->
<script lang="ts">
	import { Check, CheckCheck } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import AgentMessage from "./AgentMessage.svelte";
	import FileChip from "./FileChip.svelte";
	import { chips, cutFiles } from "./files.ts";
	import { useFiles } from "./paths.ts";
	import { box } from "./pictures.ts";
	import PictureView from "./PictureView.svelte";
	import Speaker from "./Speaker.svelte";
	import type { Sent } from "./view.ts";

	let {
		sent,
		open,
		joined,
		ontoggle,
		onretry,
		onedit,
	}: {
		sent: Sent;
		/** Said while the answer was on its way: the agent has it. */
		joined?: boolean | undefined;
		open: boolean;
		ontoggle: () => void;
		onretry?: (() => void) | undefined;
		onedit?: (() => void) | undefined;
	} = $props();

	const files = useFiles();
	const said = $derived(cutFiles(sent.text));
	const long = $derived(said.text.length > 600 || said.text.split("\n").length > 8);
	/** One picture is looked at; several are told apart. */
	const room = $derived<[number, number]>(sent.images?.length === 1 ? [340, 240] : [180, 135]);
</script>

<div class="sent" class:theirs={!!sent.from}>
	{#if sent.from}
		<AgentMessage from={sent.from} text={said.text} at={sent.at} {open} {ontoggle} />
	{/if}
	{#if sent.author}<Speaker name={sent.author} end />{/if}
	{#if sent.to}<div class="to">{sent.to}</div>{/if}
	{#if sent.images?.length}
		<div class="images">
			{#each sent.images as picture, i (`${i}:${picture.hash}`)}
				<PictureView {picture} {...box(picture, ...room)} />
			{/each}
		</div>
	{/if}
	{#if said.files.length || sent.files?.length}
		<div class="images">
			{#each chips(said.files) as file (file.path)}
				<FileChip {...file} onopen={files?.openAny} />
			{/each}
			{#each sent.files ?? [] as name, i (i)}
				<FileChip path={name} {name} />
			{/each}
		</div>
	{/if}
	{#if said.text && !sent.from}
		<div class="bubble ca-selectable" class:clipped={long && !open}>{said.text}</div>
	{/if}
	{#if long && !sent.from}
		<button type="button" class="link" aria-expanded={open} onclick={ontoggle}
			>{open ? m.chat_show_less() : m.chat_show_all()}</button
		>
	{/if}
	{#if (joined || sent.receipt) && !sent.from}
		<div class="receipt" data-receipt={joined ? "joined" : sent.receipt}>
			{#if sent.receipt === "sent"}<Check size={12} aria-hidden="true" />{:else}<CheckCheck
					size={12}
					aria-hidden="true"
				/>{/if}
			{joined
				? m.chat_receipt_joined()
				: sent.receipt === "sent"
					? m.chat_receipt_sent()
					: m.chat_receipt_got()}
		</div>
	{/if}
	{#if sent.state && sent.state !== "read" && !(sent.quiet && sent.state === "queued" && !sent.error)}
		<div class="state" data-state={sent.state}>
			<span
				>{sent.state === "sending"
					? m.chat_sent_sending()
					: sent.state === "queued"
						? m.chat_sent_queued()
						: sent.state === "failed"
							? m.chat_sent_failed()
							: sent.state === "waiting_trust"
								? m.chat_sent_waiting_trust()
								: m.chat_sent_unconfirmed()}</span
			>
			{#if sent.error}<span class="why">{sent.error}</span>{/if}
			{#if (sent.state === "failed" || sent.state === "unknown") && onretry}
				<button type="button" class="link" onclick={onretry}>{m.common_action_retry()}</button>
			{/if}
			{#if sent.state === "failed" && onedit && !sent.from}
				<button type="button" class="link" onclick={onedit}>{m.common_action_edit()}</button>
			{/if}
		</div>
	{/if}
</div>

<style>
	.sent {
		display: flex;
		flex-direction: column;
		align-items: flex-end;
		gap: 4px;
		min-width: 0;
		padding-top: 12px;
	}
	.sent.theirs,
	.theirs .images,
	.theirs .state {
		align-items: flex-start;
		justify-content: flex-start;
	}
	.to,
	.state {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.bubble {
		max-width: min(80%, 560px);
		padding: 10px 14px;
		border-radius: 18px 18px 6px 18px;
		background: color-mix(in oklab, var(--chat-accent) 20%, var(--ca-surface-base));
		font-size: 14px;
		line-height: 1.5;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	.bubble.clipped {
		max-height: 176px;
		overflow: hidden;
		mask-image: linear-gradient(to bottom, black 70%, transparent);
	}
	.images {
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 6px;
	}
	.state {
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		align-items: baseline;
		gap: 8px;
	}
	.state[data-state="failed"],
	.state[data-state="unknown"] {
		color: var(--ca-semantic-error);
	}
	.receipt {
		display: flex;
		align-items: center;
		gap: 4px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.receipt :global(svg) {
		position: relative;
		top: 0.75px;
	}
	.receipt:not([data-receipt="sent"]) :global(svg) {
		color: var(--chat-accent);
	}
	.why {
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.link {
		padding: 0;
		border: 0;
		background: none;
		font: inherit;
		font-size: 11.5px;
		text-decoration: underline;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.link:hover {
		color: var(--ca-text-primary);
	}
</style>
