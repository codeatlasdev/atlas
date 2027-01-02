<!--
	The card of words between agents, the same in a chat, on the Agents page and on a project's: who, what it is, how it
	stands, and the words folded to a few lines. Coloured at its side only while a question waits for its answer.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import MessageText from "#lib/chat/MessageText.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		label,
		waits = false,
		text,
		head,
		under,
		after,
		open,
		ontoggle,
		read,
	}: {
		label: string;
		waits?: boolean | undefined;
		text: string;
		head: Snippet;
		/** Between the head and the words: what is answered, a heading. */
		under?: Snippet | undefined;
		/** Below the words: why it did not arrive, the answer. */
		after?: Snippet | undefined;
		/** Where the place keeps it; else the card does. */
		open?: boolean | undefined;
		ontoggle?: (() => void) | undefined;
		/** Attached to the words: they were on screen. */
		read?: ((node: Element) => void | (() => void)) | undefined;
	} = $props();

	let own = $state(false);
	const shown = $derived(open ?? own);
	const long = $derived(text.length > 420 || text.split("\n").length > 6);
</script>

<article class="card" class:waits aria-label={label}>
	<header>{@render head()}</header>
	{@render under?.()}
	<div class="words ca-selectable" class:clipped={long && !shown} {@attach read}>
		<MessageText {text} />
	</div>
	{#if long}
		<button
			type="button"
			class="more"
			aria-expanded={shown}
			onclick={() => (ontoggle ? ontoggle() : (own = !own))}
			>{shown ? m.chat_show_less() : m.chat_show_all()}</button
		>
	{/if}
	{@render after?.()}
</article>

<style>
	.card {
		display: flex;
		flex-direction: column;
		align-items: stretch;
		gap: 6px;
		box-sizing: border-box;
		width: min(100%, 620px);
		min-width: 0;
		padding: 9px 12px 10px;
		border: 1px solid var(--ca-outline-subtle);
		border-left: 3px solid var(--ca-outline-default);
		border-radius: 6px 14px 14px 6px;
		background: var(--ca-surface-raised);
		text-align: left;
	}
	.waits {
		border-left-color: var(--ca-semantic-warning);
	}
	header {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
		min-width: 0;
		font-size: 12.5px;
	}
	.words {
		min-width: 0;
		padding: 0 4px;
		font-size: 13.5px;
		overflow-wrap: anywhere;
	}
	.words.clipped {
		max-height: 112px;
		overflow: hidden;
		mask-image: linear-gradient(to bottom, black 65%, transparent);
	}
	.more {
		align-self: flex-start;
		padding: 0 4px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 11.5px;
		text-decoration: underline;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.more:hover {
		color: var(--ca-text-primary);
	}
	/* What stands in the head. */
	header :global(.kind),
	header :global(time) {
		color: var(--ca-text-secondary);
		font-size: 11.5px;
	}
	header :global(time) {
		margin-left: auto;
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	header :global(.chip) {
		padding: 1px 7px;
		border-radius: 99px;
		font-size: 11px;
		font-weight: 600;
		white-space: nowrap;
	}
	header :global(.chip.warning) {
		background: color-mix(in oklab, var(--ca-semantic-warning) 16%, transparent);
		color: color-mix(in oklab, var(--ca-semantic-warning) 70%, var(--ca-text-primary));
	}
	header :global(.chip.success) {
		background: color-mix(in oklab, var(--ca-semantic-success) 14%, transparent);
		color: color-mix(in oklab, var(--ca-semantic-success) 70%, var(--ca-text-primary));
	}
	header :global(.chip.error) {
		background: color-mix(in oklab, var(--ca-semantic-error) 12%, transparent);
		color: color-mix(in oklab, var(--ca-semantic-error) 70%, var(--ca-text-primary));
	}
	header :global(.chip.info),
	header :global(.chip.neutral) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
