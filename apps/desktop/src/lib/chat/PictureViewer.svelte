<!--
	Every picture of the conversation, over the pane: arrows and swipe move, zoom from 1 to 8 (buttons, + and -, ctrl
	wheel), copy, save, use in a message, and compare with the picture of the same page or file taken before. Escape closes
	and the thread has not moved.
-->
<script lang="ts">
	import { said } from "#lib/shell/said.ts";
	import {
		Check,
		ChevronLeft,
		ChevronRight,
		Copy,
		Download,
		Minus,
		Plus,
		Reply,
		SplitSquareHorizontal,
		SquareDashedMousePointer,
		X,
	} from "@lucide/svelte";
	import { onMount } from "svelte";
	import { toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { copyPicture } from "#lib/copyPicture.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { modalOverlay } from "#lib/crew/onboarding/modalOverlay.ts";
	import { fmtTime } from "#lib/crew/chat/taskView.ts";
	import { m } from "#lib/i18n/m.ts";
	import { shortPath } from "./folder.ts";
	import Mark from "./Mark.svelte";
	import { box, pairOf, tileWidth, type Shot } from "./pictures.ts";
	import { usePictures } from "./pictureSource.ts";
	import PictureView from "./PictureView.svelte";
	import { crop, type Rect } from "./region.ts";
	import { ownsKey } from "./ownKey.ts";
	import { toolName } from "./tools.ts";
	import { zoomed } from "./viewer.ts";
	import { duration, originText } from "./words.ts";
	import type { PictureRef } from "./wire.ts";

	let {
		all,
		index,
		onindex,
		onclose,
		onuse,
		onsave,
		onmark,
		folder,
	}: {
		all: Shot[];
		index: number;
		onindex: (i: number) => void;
		onclose: () => void;
		/** Attaches it to the message box. */
		onuse?: ((picture: PictureRef) => unknown) | undefined;
		/** Saves the file where the person says: only a place that can write one gives it. */
		onsave?: ((picture: PictureRef) => unknown) | undefined;
		/** Takes a marked part of a picture, with the person's words about it. */
		onmark?: ((region: File, words: string) => unknown) | undefined;
		/** The conversation's folder: a file's caption is read from it. */
		folder?: string | undefined;
	} = $props();

	const source = usePictures();
	const shot = $derived(all[index]!);
	const current = $derived(shot.picture);
	const pair = $derived(pairOf(all, index));
	let zoom = $state(1);
	let compare = $state(false);
	let stageW = $state(800);
	let stageH = $state(500);
	let close = $state<HTMLButtonElement>();
	let viewer = $state<HTMLDivElement>();
	let pressed: number | undefined;

	// Two pictures side by side need room; in a narrow pane one is shown at a time, and holding B shows the other one.
	const narrow = $derived(stageW < 640);
	let holding = $state(false);
	let marking = $state(false);
	const markable = $derived(!!onmark && !current.state);
	const seen = $derived((narrow && (compare || holding) && pair?.find((s) => s !== shot)) || shot);
	const sides = $derived(pair && compare && !narrow ? pair : undefined);
	const half = $derived(sides ? (stageW - 12) / 2 : stageW);
	// What it is (the tool, or where it came from), of what, and when.
	const caption = $derived(
		[
			shot.tool ? toolName(shot.tool) : originText(current.origin),
			current.alt || (current.target && shortPath(current.target, folder)),
			shot.at ? fmtTime(shot.at) : "",
		]
			.filter(Boolean)
			.join(" · "),
	);
	/** A stretch of more than a minute between two pictures is said, not drawn to scale. */
	const gap = (i: number) => {
		const [a, b] = [all[i - 1]?.at, all[i]!.at];
		return a && b && b - a > 60_000 ? duration(b - a) : undefined;
	};

	const had = document.activeElement as HTMLElement | null;
	$effect(() => close?.focus());
	onMount(() => () => had?.focus?.({ preventScroll: true }));

	function go(to: number) {
		if (to < 0 || to >= all.length) return;
		zoom = 1;
		compare = holding = marking = false;
		onindex(to);
	}

	const toggleZoom = () => (zoom = zoom > 1 ? 1 : 2.5);

	function keydown(e: KeyboardEvent) {
		if (!ownsKey(e, viewer)) return;
		// While marking, the arrows and the letters are the region's and the words'; Escape leaves the marking only.
		if (marking) {
			if (e.key !== "Escape") return;
			e.preventDefault();
			e.stopPropagation();
			marking = false;
			return;
		}
		if (e.key.toLowerCase() === "m" && markable && !e.metaKey && !e.ctrlKey && !e.altKey) {
			e.preventDefault();
			e.stopPropagation();
			marking = true;
			return;
		}
		if (e.key.toLowerCase() === "b" && narrow && pair && !e.metaKey && !e.ctrlKey) {
			e.preventDefault();
			e.stopPropagation();
			holding = true;
			return;
		}
		const act =
			e.key === "ArrowRight"
				? () => go(index + 1)
				: e.key === "ArrowLeft"
					? () => go(index - 1)
					: e.key === "Escape"
						? onclose
						: e.key === "+" || e.key === "="
							? () => (zoom = zoomed(zoom, 1))
							: e.key === "-"
								? () => (zoom = zoomed(zoom, -1))
								: e.key === "0"
									? () => (zoom = 1)
									: undefined;
		if (!act) return;
		// The app's own keys (Escape stops a turn) never see what the viewer handles.
		e.preventDefault();
		e.stopPropagation();
		act();
	}

	/** The picture just copied: its button says so where the person is looking. */
	let copied = $state<string>();
	async function copy() {
		try {
			await copyPicture(source.read(current));
			copied = current.hash;
			said(m.chat_picture_copied());
		} catch {
			toast.error(m.viewers_files_image_viewer_copy_failed());
		}
	}

	async function save() {
		try {
			await onsave?.(current);
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function markPart(url: string, rect: Rect, words: string) {
		try {
			const name = (current.name ?? "picture").replace(/\.\w+$/, "");
			await onmark?.(await crop(url, rect, `${name}-region.png`), words);
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function use() {
		try {
			await onuse?.(current);
			onclose();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

<svelte:window onkeydowncapture={keydown} onkeyup={(e) => e.key.toLowerCase() === "b" && (holding = false)} />

<div
	bind:this={viewer}
	data-chat
	tabindex="-1"
	use:modalOverlay
	class="viewer"
	data-native-cover
	role="dialog"
	aria-modal="true"
	aria-label={m.chat_viewer()}
>
	<header>
		<span class="caption">{caption}</span>
		<span class="pos">{index + 1} / {all.length}</span>
		<button
			type="button"
			aria-label={m.chat_zoom_out()}
			title={m.chat_zoom_out()}
			disabled={zoom <= 1}
			onclick={() => (zoom = zoomed(zoom, -1))}><Minus size={16} /></button
		>
		<button
			type="button"
			aria-label={m.chat_zoom_in()}
			title={m.chat_zoom_in()}
			disabled={zoom >= 8}
			onclick={() => (zoom = zoomed(zoom, 1))}><Plus size={16} /></button
		>
		{#if pair}
			<button
				type="button"
				aria-pressed={compare}
				title={narrow ? m.chat_compare_hold() : undefined}
				onclick={() => (compare = !compare)}
				><SplitSquareHorizontal size={16} aria-hidden="true" />{m.chat_compare()}</button
			>
		{/if}
		{#if markable}
			<button type="button" aria-pressed={marking} onclick={() => (marking = !marking)}
				><SquareDashedMousePointer size={16} aria-hidden="true" />{m.chat_picture_mark()}<kbd
					aria-hidden="true">M</kbd
				></button
			>
		{/if}
		<button type="button" aria-label={m.common_action_copy()} title={m.common_action_copy()} onclick={copy}
			>{#if copied === current.hash}<Check size={16} />{:else}<Copy size={16} />{/if}</button
		>
		{#if onsave}
			<button type="button" aria-label={m.chat_picture_save()} title={m.chat_picture_save()} onclick={save}
				><Download size={16} /></button
			>
		{/if}
		{#if onuse}
			<button type="button" onclick={use}><Reply size={16} aria-hidden="true" />{m.chat_picture_use()}</button
			>
		{/if}
		<button
			type="button"
			bind:this={close}
			aria-label={m.common_action_close()}
			title={m.common_action_close()}
			onclick={onclose}><X size={18} /></button
		>
	</header>
	<div class="middle">
		<button
			type="button"
			aria-label={m.chat_picture_previous()}
			disabled={index === 0}
			onclick={() => go(index - 1)}><ChevronLeft size={22} /></button
		>
		<div
			class="stage"
			role="presentation"
			bind:clientWidth={stageW}
			bind:clientHeight={stageH}
			onpointerdown={(e) => (pressed = e.clientX)}
			onpointerup={(e) => {
				const moved = pressed === undefined ? 0 : e.clientX - pressed;
				pressed = undefined;
				// A drag that marks a region is not a swipe.
				if (!marking && zoom === 1 && Math.abs(moved) > 50) go(index + (moved < 0 ? 1 : -1));
			}}
			onwheel={(e) => {
				if (!e.ctrlKey) return;
				e.preventDefault();
				zoom = zoomed(zoom, e.deltaY < 0 ? 1 : -1);
			}}
		>
			<div class="pair">
				{#if marking}
					{#await source.load(current, "full") then url}
						<Mark
							{url}
							name={current.alt || current.target || originText(current.origin)}
							maxWidth={stageW}
							maxHeight={Math.max(120, stageH - 90)}
							onmark={(rect, words) => markPart(url, rect, words)}
						/>
					{:catch}
						<p>{m.chat_picture_failed()}</p>
					{/await}
				{:else if sides}
					{#each sides as side, n (n)}
						{@const size = box(side.picture, half, stageH)}
						<figure>
							<PictureView
								picture={side.picture}
								width={size.width * zoom}
								height={size.height * zoom}
								size="full"
								onopen={toggleZoom}
								zoomed={zoom > 1}
							/>
							<figcaption>{n === 0 ? m.chat_before() : m.chat_after()}</figcaption>
						</figure>
					{/each}
				{:else}
					{@const size = box(seen.picture, stageW, stageH)}
					<figure>
						<PictureView
							picture={seen.picture}
							width={size.width * zoom}
							height={size.height * zoom}
							size="full"
							onopen={toggleZoom}
							zoomed={zoom > 1}
						/>
						{#if narrow && pair}<figcaption>
								{seen === pair[0] ? m.chat_before() : m.chat_after()}
							</figcaption>{/if}
					</figure>
				{/if}
			</div>
		</div>
		<button
			type="button"
			aria-label={m.chat_picture_next()}
			disabled={index === all.length - 1}
			onclick={() => go(index + 1)}><ChevronRight size={22} /></button
		>
	</div>
	<div class="film">
		{#each all as { picture }, i (`${i}:${picture.hash}`)}
			{@const later = gap(i)}
			{#if later}<span class="gap">{later}</span>{/if}
			<span class="tile" class:on={i === index}>
				<PictureView
					{picture}
					width={tileWidth(picture)}
					height={44}
					onopen={() => go(i)}
					current={i === index}
				/>
			</span>
		{/each}
	</div>
</div>

<style>
	.viewer {
		position: absolute;
		inset: 0;
		z-index: 20;
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 8px;
		outline: none;
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		font-size: 12.5px;
	}
	header {
		/* With the viewer's own 8px, as tall as the band of the window's buttons: the picture starts under them. */
		min-height: calc(var(--title-pad) + var(--title-row) - 8px);
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
	}
	/* The viewer covers the window, whose own buttons are drawn over it: left on macOS, right elsewhere (#1591). */
	:global(html:not(.opaque-window)) header {
		padding-left: var(--lights-inset);
	}
	:global(html.custom-chrome) header {
		padding-right: var(--caption-controls);
	}
	.caption {
		flex: 1;
		min-width: 120px;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	kbd {
		padding: 0 4px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 4px;
		font: inherit;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.pos {
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	header button,
	.middle > button {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		gap: 4px;
		min-width: 28px;
		height: 28px;
		padding: 0 6px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		cursor: default;
	}
	button:hover:not(:disabled),
	header button[aria-pressed="true"] {
		background: var(--ca-vibrancy-fill);
	}
	button:disabled {
		opacity: 0.35;
	}
	.middle {
		display: flex;
		align-items: center;
		flex: 1;
		min-height: 0;
		gap: 4px;
	}
	.stage {
		display: flex;
		flex: 1;
		min-width: 0;
		height: 100%;
		overflow: auto;
		touch-action: pan-y;
	}
	.pair {
		display: flex;
		gap: 12px;
		margin: auto;
	}
	.pair :global(.picture) {
		max-width: none;
	}
	figure {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		margin: 0;
	}
	figcaption {
		color: var(--ca-text-secondary);
	}
	.film {
		display: flex;
		flex: none;
		gap: 6px;
		overflow-x: auto;
		padding: 2px;
	}
	.gap {
		align-self: center;
		flex: none;
		padding: 0 4px;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.film .tile {
		display: flex;
		flex: none;
		border-radius: 10px;
		outline: 2px solid transparent;
	}
	.film .tile.on {
		outline-color: var(--chat-accent, var(--ca-brand-main));
	}
</style>
