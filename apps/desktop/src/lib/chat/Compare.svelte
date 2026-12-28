<!--
	The new look at something over the one before it, with a handle between: drag it, or move it with the arrows. A press
	opens the newer one; the viewer has both.
-->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import PictureView from "./PictureView.svelte";
	import type { PictureRef } from "./wire.ts";

	let {
		before,
		after,
		width,
		height,
	}: { before: PictureRef; after: PictureRef; width: number; height: number } = $props();

	let at = $state(50);
</script>

<div class="compare" style:width="{width}px" style:--tall="{height}px">
	<PictureView picture={after} {width} {height} size="full" />
	<div class="before" style:clip-path="inset(0 {100 - at}% 0 0)" inert>
		<PictureView picture={before} {width} {height} size="full" still />
	</div>
	<span class="line" style:left="{at}%" aria-hidden="true"></span>
	<input type="range" min="0" max="100" aria-label={m.chat_picture_compare()} bind:value={at} />
	<span class="tag" aria-hidden="true">{m.chat_before()}</span>
	<span class="tag after" aria-hidden="true">{m.chat_after()}</span>
</div>

<style>
	.compare {
		position: relative;
		display: flex;
		max-width: 100%;
	}
	.before {
		position: absolute;
		inset: 0;
		display: flex;
		pointer-events: none;
	}
	.line {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 2px;
		margin-left: -1px;
		background: var(--chat-accent, var(--ca-brand-main));
		pointer-events: none;
	}
	/* A band at the foot: the pictures above it stay pressable. */
	input {
		position: absolute;
		left: 0;
		bottom: 6px;
		width: 100%;
		height: 24px;
		margin: 0;
		appearance: none;
		background: none;
		pointer-events: none;
	}
	input::-webkit-slider-thumb {
		appearance: none;
		width: 24px;
		height: 24px;
		border: 2px solid #fff;
		border-radius: 50%;
		background: var(--chat-accent, var(--ca-brand-main));
		pointer-events: auto;
		cursor: ew-resize;
	}
	input::-moz-range-thumb {
		width: 20px;
		height: 20px;
		border: 2px solid #fff;
		border-radius: 50%;
		background: var(--chat-accent, var(--ca-brand-main));
		pointer-events: auto;
		cursor: ew-resize;
	}
	input:focus-visible::-webkit-slider-thumb {
		outline: 2px solid var(--ca-text-primary);
		outline-offset: 2px;
	}
	.tag {
		position: absolute;
		top: 6px;
		left: 6px;
		padding: 1px 6px;
		border-radius: 5px;
		background: rgb(0 0 0 / 0.65);
		font-size: 11px;
		color: #fff;
		pointer-events: none;
	}
	.tag.after {
		left: auto;
		right: 6px;
	}
</style>
