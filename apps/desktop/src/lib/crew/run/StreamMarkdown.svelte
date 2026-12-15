<!--
	One message of a crewmate's reply as markdown. A finished one renders at once; the one being written re-renders at most
	once per animation frame (a chunk lands about seven times a second, a frame is not wasted on each), with a caret at its
	end that is not drawn under reduced motion. When the task settles the reply replaces it in the same render.
-->
<script lang="ts">
	import { onDestroy } from "svelte";
	import { renderMarkdown } from "#lib/viewers/markdown.ts";

	let { text, open }: { text: string; open: boolean } = $props();

	let html = $state("");
	let primed = false;
	let frame = 0;
	const render = (t: string) => renderMarkdown(t, "", false);

	$effect(() => {
		const t = text;
		if (!open || !primed) {
			primed = true;
			html = render(t);
			return;
		}
		if (frame) return;
		frame = requestAnimationFrame(() => {
			frame = 0;
			html = render(text);
		});
	});
	onDestroy(() => frame && cancelAnimationFrame(frame));
</script>

<div class="md-result ca-selectable stream-md" class:open>{@html html}</div>

<style>
	/* The caret sits at the end of the last block, so it follows the text instead of standing on a line of its own. */
	.stream-md.open > :global(:last-child)::after {
		content: "";
		display: inline-block;
		width: 2px;
		height: 1em;
		margin-left: 2px;
		vertical-align: text-bottom;
		background: var(--crew, var(--ca-brand-main));
		animation: caret 1s steps(1) infinite;
	}
	@keyframes caret {
		50% {
			opacity: 0;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.stream-md.open > :global(:last-child)::after {
			display: none;
		}
	}
</style>
