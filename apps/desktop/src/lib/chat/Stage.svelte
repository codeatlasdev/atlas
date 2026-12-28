<!--
	What a running turn looks at: the newest picture large enough to understand (never upscaled), over the one of the same
	target taken before it, with a handle to compare; the earlier ones still on stage as tiles under it. A burst swaps the
	large one at most twice a second.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { box, tileWidth } from "./pictures.ts";
	import Compare from "./Compare.svelte";
	import PictureView from "./PictureView.svelte";
	import { widthOf } from "./sized.ts";
	import type { PictureRef } from "./wire.ts";
	import { originText } from "./words.ts";

	let {
		pictures,
		history,
		origin,
		target,
	}: { pictures: PictureRef[]; history: PictureRef[]; origin: string; target?: string | undefined } =
		$props();

	let shown = $state(untrack(() => pictures.at(-1)!));
	let swapped = 0;
	$effect(() => {
		const newest = pictures.at(-1)!;
		if (untrack(() => shown.hash) === newest.hash) return;
		const wait = Math.max(0, swapped + 500 - performance.now());
		const swap = setTimeout(() => ((shown = newest), (swapped = performance.now())), wait);
		return () => clearTimeout(swap);
	});

	let column = $state(480);
	const size = $derived(box(shown, Math.min(480, column || 480), 320));
	// A tall page is letterboxed in a box wide enough to read, never one wider than the picture itself.
	const width = $derived(Math.max(size.width, Math.min(320, column || 320, shown.width || 320)));
	const before = $derived.by(() => {
		if (!shown.target || shown.state) return;
		const at = history.findIndex((p) => p.hash === shown.hash);
		return history.slice(0, Math.max(0, at)).findLast((p) => p.target === shown.target && !p.state);
	});
	const from = $derived(originText(origin));
	const earlier = $derived(pictures.filter((p) => p.hash !== shown.hash));
</script>

<div class="stage" {@attach widthOf((w) => (column = w))}>
	{#key shown.hash}
		<div class="large">
			{#if before}
				<Compare {before} after={shown} {width} height={size.height} />
			{:else}
				<PictureView picture={shown} {width} height={size.height} size="full" />
			{/if}
		</div>
	{/key}
	<div class="caption">
		<span>{from}{target ? ` · ${target}` : ""}</span>
		{#if pictures.length > 1}<b>×{pictures.length}</b>{/if}
	</div>
	{#if earlier.length}
		<div class="tiles">
			{#each earlier.slice(-8) as picture, i (`${i}:${picture.hash}`)}
				<PictureView {picture} width={tileWidth(picture)} height={56} />
			{/each}
		</div>
	{/if}
</div>

<style>
	.stage {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		min-width: 0;
	}
	.large {
		display: flex;
		max-width: 100%;
		animation: appear 150ms ease-out;
	}
	@media (prefers-reduced-motion: reduce) {
		.large {
			animation: none;
		}
	}
	@keyframes appear {
		from {
			opacity: 0.3;
		}
	}
	.caption {
		display: flex;
		gap: 8px;
		max-width: 100%;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.caption span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.tiles {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
</style>
