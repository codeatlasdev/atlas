<!-- Settled pictures as small tiles: eight, then how many more. Opening any walks them all in the viewer. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import { widthOf } from "./sized.ts";
	import { tileWidth } from "./pictures.ts";
	import { usePictures } from "./pictureSource.ts";
	import PictureView from "./PictureView.svelte";
	import type { PictureRef } from "./wire.ts";

	let { pictures }: { pictures: PictureRef[] } = $props();
	const source = usePictures();
	let width = $state(736);
	/** As many as fit on one line, eight at most; room is kept for "+N". */
	const shown = $derived.by(() => {
		const most = Math.min(8, pictures.length);
		let used = pictures.length > most ? 62 : 0;
		let n = 0;
		while (n < most && used + tileWidth(pictures[n]!) <= width) used += tileWidth(pictures[n++]!) + 6;
		// The last tile gives its place to the count when not all fit.
		return n < most && n > 1 && used + 62 > width ? n - 1 : Math.max(1, n);
	});
</script>

<div
	class="strip"
	{@attach widthOf((w) => (width = w))}
	role="group"
	aria-label={m.chat_pictures({ count: pictures.length })}
>
	{#each pictures.slice(0, shown) as picture, i (`${i}:${picture.hash}`)}
		<PictureView {picture} width={tileWidth(picture)} height={56} />
	{/each}
	{#if pictures.length > shown}
		<button type="button" class="more" onclick={() => source.open(pictures[shown]!)}
			>+{pictures.length - shown}</button
		>
	{/if}
</div>

<style>
	.strip {
		display: flex;
		gap: 6px;
		min-width: 0;
		overflow: hidden;
		padding: 4px 0;
	}
	.more {
		width: 56px;
		height: 56px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-raised);
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
</style>
