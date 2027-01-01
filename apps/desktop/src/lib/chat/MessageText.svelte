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
	import { drawFigures } from "./drawings.ts";
	import { revealed, STEP_MS } from "./pace.ts";
	import { drawImages, linkOutside, linkPaths, useFiles } from "./paths.ts";
	import { exists, pictureUrl } from "./reach.ts";

	let { text, streaming = false }: { text: string; streaming?: boolean } = $props();

	const blocksOf = safeBlocks();
	const still = typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;
	const files = useFiles();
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

	$effect(() => {
		void blocks;
		if (streaming || !root) return;
		drawFigures(root);
		if (!files) return;
		linkPaths(root, files);
		void linkOutside(root, files, exists);
		void drawImages(root, files, pictureUrl);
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
	.md-result :global(:is(kbd, .pill)) {
		padding: 1px 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 5px;
		background: var(--ca-vibrancy-fill);
		font: inherit;
		font-size: 0.85em;
	}
	.md-result :global(kbd) {
		border-bottom-width: 2px;
	}
	.md-result :global(mark) {
		padding: 0 3px;
		border-radius: 3px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 30%, transparent);
		color: inherit;
	}
	.md-result :global(:is(sub, sup)) {
		font-size: 0.75em;
		line-height: 0;
	}
	/* The box is the mark of the line: no bullet beside it. */
	.md-result :global(li:has(> input[type="checkbox"], > p:first-child > input[type="checkbox"])) {
		margin-left: -20px;
		list-style: none;
	}
	.md-result :global(li input[type="checkbox"]) {
		appearance: none;
		width: 14px;
		height: 14px;
		margin: 0 7px 0 0;
		vertical-align: -2px;
		border: 1.5px solid var(--ca-text-secondary);
		border-radius: 4px;
	}
	.md-result :global(li input[type="checkbox"]:checked) {
		border-color: var(--ca-semantic-success);
		background: var(--ca-semantic-success);
		box-shadow: inset 0 0 0 2.5px var(--ca-surface-base);
	}
	.md-result :global(hr) {
		margin: 4px 0;
		border: 0;
		border-top: 1px solid var(--ca-outline-subtle);
	}
	.md-result :global(:is(.tagged, .fold, .callout)) {
		display: flow-root;
		padding: 10px 14px 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 12px;
		background: color-mix(in oklab, var(--ca-surface-raised) 72%, transparent);
	}
	.md-result :global(:is(.tagged, .callout, .fold > div) > * + *) {
		margin-top: 8px;
	}
	.md-result :global(.tagged-title) {
		margin-bottom: 10px;
		font-size: 12.5px;
		font-weight: 650;
	}
	.md-result :global(.tagged dl) {
		display: grid;
		gap: 8px;
		margin: 0;
		font-size: 13px;
	}
	.md-result :global(.tagged dl > div) {
		display: grid;
		grid-template-columns: minmax(84px, 116px) minmax(0, 1fr);
		gap: 12px;
	}
	.md-result :global(.tagged dl > div + div) {
		padding-top: 8px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	.md-result :global(:is(.tagged dt, .tagged .none)) {
		color: var(--ca-text-secondary);
	}
	.md-result :global(.tagged dd) {
		margin: 0;
	}
	.md-result :global(.tagged dd ul) {
		padding-left: 16px;
	}
	.md-result :global(.fold) {
		padding: 0;
	}
	.md-result :global(.fold > summary) {
		padding: 8px 14px;
		border-radius: 12px;
		font-weight: 550;
		cursor: default;
	}
	.md-result :global(.fold > summary:hover) {
		background: var(--ca-vibrancy-fill);
	}
	.md-result :global(.fold > summary:focus-visible) {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: -2px;
	}
	.md-result :global(.fold > div) {
		padding: 4px 14px 12px;
	}
	.md-result :global(.callout) {
		--tone: var(--ca-brand-main);
		border-color: color-mix(in oklab, var(--tone) 35%, transparent);
		background: color-mix(in oklab, var(--tone) 9%, transparent);
	}
	.md-result :global(.callout[data-kind="tip"]) {
		--tone: var(--ca-semantic-success);
	}
	.md-result :global(.callout[data-kind="warning"]) {
		--tone: var(--ca-semantic-warning);
	}
	.md-result :global(.callout[data-kind="caution"]) {
		--tone: var(--ca-semantic-error);
	}
	.md-result :global(.callout-title) {
		display: flex;
		align-items: center;
		gap: 7px;
		font-size: 13px;
		font-weight: 650;
	}
	.md-result :global(.callout-title svg) {
		flex: none;
		translate: 0 0.75px;
		color: var(--tone);
	}
	.md-result :global(.formula:not(.drawn)) {
		font-family: var(--mono);
		font-size: 0.89em;
	}
	.md-result :global(.formula math) {
		font-family: "STIX Two Math", "Cambria Math", "Latin Modern Math", math;
		font-size: 1.12em;
	}
	.md-result :global(:is(.formula-line, .formula.drawn[data-display])) {
		display: block;
		padding: 4px 0;
		overflow-x: auto;
		overflow-y: hidden;
		text-align: center;
	}
	.md-result :global(.diagram) {
		display: flex;
		justify-content: safe center;
		padding: 16px;
		overflow: auto;
		max-height: 560px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 0 0 10px 10px;
	}
	.md-result :global(.diagram svg) {
		flex: none;
		max-width: 100%;
		height: auto;
	}
	.md-result :global(.code-block.drawn:not(.source) :is(pre.code, .code-wrap)),
	.md-result :global(.code-block.source .diagram),
	.md-result :global(.code-block:not(.drawn) .code-source) {
		display: none;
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
		padding: 10px 12px;
		overflow-x: auto;
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		/* The editor's background: the theme guarantees every syntax colour reads on it. */
		background: var(--ca-surface-base);
		line-height: 1.55;
	}
	.md-result :global(pre.code code) {
		padding: 0;
		background: none;
		overflow-wrap: normal;
		font-size: 12.5px;
	}
	.md-result :global(:is(.code-block, .table-block)) {
		position: relative;
	}
	.md-result :global(.code-block pre.code) {
		border-radius: 0 0 10px 10px;
	}
	.md-result :global(.code-block.wrapped pre.code) {
		white-space: pre-wrap;
	}
	.md-result :global(.code-block.wrapped pre.code code) {
		overflow-wrap: anywhere;
	}
	.md-result :global(.code-head) {
		display: flex;
		align-items: center;
		gap: 2px;
		padding: 2px 4px 2px 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-bottom: 0;
		border-radius: 10px 10px 0 0;
		background: var(--ca-surface-sunken);
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.md-result :global(.code-lang) {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.md-result :global(:is(.code-copy, .code-wrap, .code-source, .table-copy)) {
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.md-result
		:global(
			:is(.code-copy, .code-wrap, .code-source, .table-copy):is(:hover, :focus-visible, [aria-pressed="true"])
		) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	/* Over the table's corner, seen when the pointer or the focus is on the table. */
	.md-result :global(.table-copy) {
		position: absolute;
		top: 2px;
		right: 2px;
		background: var(--ca-surface-raised);
		opacity: 0;
	}
	.md-result :global(.table-block:hover .table-copy),
	.md-result :global(.table-copy:focus-visible) {
		opacity: 1;
	}
	.md-result :global(.reply-image) {
		display: block;
		max-width: 100%;
		margin: 4px 0;
		padding: 0;
		overflow: hidden;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 10px;
		background: var(--ca-surface-sunken);
		cursor: default;
	}
	.md-result :global(.reply-image img) {
		display: block;
		max-width: 100%;
		max-height: 360px;
		object-fit: contain;
	}
	.md-result :global(a[data-path]) {
		text-decoration: underline;
		text-underline-offset: 2px;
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
