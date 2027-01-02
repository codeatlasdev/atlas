<!--
	One picture, for the project chat and the crew's captures alike. Its box is reserved from the known size before a byte
	arrives, so nothing moves; bytes are read only near the viewport. Loading, failed, too big, removed and not allowed
	keep the box and say so.
-->
<script lang="ts">
	import { ImageOff, Lock, Trash2 } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { usePictures } from "./pictureSource.ts";
	import type { PictureRef } from "./wire.ts";
	import { originText } from "./words.ts";

	let {
		picture,
		width,
		height,
		size = "thumb",
		onopen,
		zoomed,
		current,
		still = false,
	}: {
		picture: PictureRef;
		/** The reserved box, in CSS pixels. */
		width: number;
		height: number;
		size?: "thumb" | "full";
		onopen?: (() => void) | undefined;
		/** Inside the viewer a press zooms: whether it is zoomed now. */
		zoomed?: boolean | undefined;
		/** The one a row of tiles is on. */
		current?: boolean | undefined;
		/** Only drawn, under another one: nothing to press. */
		still?: boolean | undefined;
	} = $props();

	const source = usePictures();
	let near = $state(false);
	let url = $state<string>();
	let reason = $state<PictureRef["state"]>();

	function seen(node: HTMLElement) {
		if (typeof IntersectionObserver === "undefined") {
			near = true;
			return;
		}
		const watch = new IntersectionObserver((entries) => (near ||= entries.some((e) => e.isIntersecting)), {
			rootMargin: "400px",
		});
		watch.observe(node);
		return () => watch.disconnect();
	}

	$effect(() => {
		const wanted = picture;
		const wantedSize = size;
		reason = wanted.state;
		url = undefined;
		if (!near || wanted.state) return;
		let stale = false;
		source.load(wanted, wantedSize).then(
			(u) => !stale && (url = u),
			(e: { state?: PictureRef["state"] }) => !stale && (reason = e?.state ?? "failed"),
		);
		return () => (stale = true);
	});

	const name = $derived(picture.alt || picture.target || originText(picture.origin));
	const words = $derived(
		reason === "too_big"
			? m.chat_picture_too_big()
			: reason === "removed"
				? m.chat_picture_removed()
				: reason === "denied"
					? m.chat_picture_denied()
					: reason
						? m.chat_picture_failed()
						: m.chat_picture_loading(),
	);
	const short = $derived(
		reason === "too_big"
			? m.chat_picture_short_big()
			: reason === "removed"
				? m.chat_picture_short_removed()
				: reason === "denied"
					? m.chat_picture_short_denied()
					: m.chat_failed(),
	);
</script>

<svelte:element
	this={still ? "div" : "button"}
	type={still ? undefined : "button"}
	role={still ? "presentation" : undefined}
	class="picture"
	style:width="{width}px"
	style:aspect-ratio="{width} / {height}"
	data-state={reason ?? (url ? "ready" : "loading")}
	aria-label={still
		? undefined
		: !url
			? `${words}: ${name}`
			: zoomed === undefined
				? m.chat_picture_open({ name })
				: `${zoomed ? m.chat_zoom_out() : m.chat_zoom_in()}: ${name}`}
	aria-pressed={zoomed}
	aria-current={current}
	title={zoomed !== undefined && url ? undefined : url ? name : words}
	disabled={still ? undefined : !onopen && !source.open}
	onclick={still ? undefined : () => (onopen ? onopen() : source.open(picture))}
	{@attach seen}
>
	{#if url}
		<img src={url} alt={name} decoding="async" draggable="false" />
	{:else}
		<span class="words">
			{#if reason === "removed"}<Trash2 size={14} aria-hidden="true" />{:else if reason === "denied"}<Lock
					size={14}
					aria-hidden="true"
				/>{:else if reason}<ImageOff size={14} aria-hidden="true" />{/if}
			{#if width >= 140}<span>{words}</span>{:else if reason}<span class="short">{short}</span>{/if}
		</span>
	{/if}
</svelte:element>

<style>
	.picture {
		display: grid;
		place-items: center;
		flex: none;
		box-sizing: border-box;
		max-width: 100%;
		padding: 0;
		overflow: hidden;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		cursor: default;
	}
	img {
		display: block;
		width: 100%;
		height: 100%;
		object-fit: contain;
	}
	.short {
		max-width: 100%;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-size: 11px;
		line-height: 1.2;
	}
	.words {
		min-width: 0;
		max-width: 100%;
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		padding: 4px;
		font: inherit;
		font-size: 11.5px;
		text-align: center;
		color: var(--ca-text-secondary);
	}
</style>
