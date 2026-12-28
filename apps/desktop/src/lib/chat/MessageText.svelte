<!--
	What an agent wrote. Drawn block by block with the app's safe renderer, so only the open block is parsed again while
	it streams. New words arrive whole, paced over at most 350 ms in steps of 120 ms. There is no fade on them: a highlight
	over the new words cost a third of the chat's streaming processor time. Reduced motion shows them at once; a message
	scrolled back into view is never replayed.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { replyClicks } from "#lib/crew/chat/replyClicks.ts";
	import { safeBlocks } from "./blocks.ts";
	import { revealed, STEP_MS } from "./pace.ts";

	let { text, streaming = false }: { text: string; streaming?: boolean } = $props();

	const blocksOf = safeBlocks();
	const still = typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;
	let root = $state<HTMLElement>();
	let shown = $state(untrack(() => text.length));
	const blocks = $derived(blocksOf(streaming && !still ? text.slice(0, shown) : text));

	$effect(() => {
		const full = text;
		if (!streaming || still) {
			shown = full.length;
			return;
		}
		const held = untrack(() => Math.min(shown, full.length));
		const started = performance.now();
		// A few steps per arrival, not one per frame: each step draws the open block again.
		let step = setTimeout(function next() {
			const upTo = revealed(full, held, performance.now() - started);
			if (upTo > untrack(() => shown)) shown = upTo;
			if (upTo < full.length) step = setTimeout(next, STEP_MS);
		}, STEP_MS);
		return () => clearTimeout(step);
	});
</script>

<div class="md-result ca-selectable" bind:this={root} {@attach replyClicks}>
	{#each blocks as html, i (i)}
		<div class="block">{@html html}</div>
	{/each}
</div>

<style>
	.md-result {
		min-width: 0;
		font-size: 14px;
		line-height: 1.6;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	.block + .block {
		margin-top: 8px;
	}
	.md-result :global(:is(p, ul, ol, blockquote)) {
		margin: 0;
	}
	.md-result :global(:is(ul, ol)) {
		padding-left: 20px;
	}
	.md-result :global(li + li) {
		margin-top: 2px;
	}
	.md-result :global(:is(h1, h2, h3, h4)) {
		margin: 8px 0 0;
		font-size: 15px;
		line-height: 1.4;
	}
	.md-result :global(h1) {
		font-size: 17px;
	}
	.md-result :global(a) {
		color: var(--chat-accent);
	}
	.md-result :global(blockquote) {
		padding-left: 10px;
		border-left: 2px solid var(--ca-outline-subtle);
		color: var(--ca-text-secondary);
	}
	.md-result :global(code) {
		font-family: var(--mono);
		font-size: 0.89em;
		padding: 1px 4px;
		border-radius: 4px;
		background: var(--ca-vibrancy-fill);
	}
	.md-result :global(pre.code) {
		position: relative;
		margin: 0;
		padding: 10px 36px 10px 12px;
		overflow-x: auto;
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		line-height: 1.55;
	}
	.md-result :global(pre.code code) {
		padding: 0;
		background: none;
		overflow-wrap: normal;
		font-size: 12.5px;
	}
	.md-result :global(.code-copy) {
		position: absolute;
		top: 6px;
		right: 6px;
		display: grid;
		place-items: center;
		width: 26px;
		height: 26px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: var(--ca-surface-raised);
		color: var(--ca-text-secondary);
		cursor: default;
		opacity: 0.7;
	}
	.md-result :global(.code-copy:is(:hover, :focus-visible)) {
		opacity: 1;
		color: var(--ca-text-primary);
	}
	.md-result :global(table) {
		display: block;
		overflow-x: auto;
		border-collapse: collapse;
		font-size: 13px;
	}
	.md-result :global(:is(th, td)) {
		padding: 4px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		text-align: left;
	}
</style>
