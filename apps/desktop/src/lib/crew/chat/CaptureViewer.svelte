<script lang="ts">
	/**
	 * CaptureViewer — a task's captures full size over the app. Left and right arrows (and the buttons) move between
	 * them, Escape or a click outside closes it. It is a modal dialog: the rest of the app is inert while it is open,
	 * focus moves into it and goes back to what opened it when it closes.
	 */
	import { onMount } from "svelte";
	import { ChevronLeft, ChevronRight, X } from "@lucide/svelte";
	import { modalOverlay } from "#lib/crew/onboarding/modalOverlay.ts";
	import type { LoadedImage } from "#lib/crew/attachments.ts";
	import BlobImg from "./BlobImg.svelte";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		items: { label: string; load: () => Promise<LoadedImage> }[];
		index: number;
		onindex: (i: number) => void;
		onclose: () => void;
	}

	let { items, index, onindex, onclose }: Props = $props();

	const current = $derived(items[index]);
	const image = $derived(current.load());

	let closeBtn = $state<HTMLButtonElement | undefined>();
	// What had the focus (the thumbnail that was clicked) gets it back when the viewer goes.
	const before = document.activeElement as HTMLElement | null;
	$effect(() => closeBtn?.focus());
	onMount(() => () => before?.focus?.());

	function go(to: number) {
		if (to >= 0 && to < items.length) onindex(to);
	}

	function keydown(e: KeyboardEvent) {
		const move = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
		if (move === 0 && e.key !== "Escape") return;
		// The app's own keys (Escape stops a task) never see what the viewer handles.
		e.preventDefault();
		e.stopPropagation();
		if (e.key === "Escape") onclose();
		else go(index + move);
	}
</script>

<svelte:window onkeydown={keydown} />

<div
	use:modalOverlay
	class="viewer"
	data-native-cover
	role="dialog"
	aria-modal="true"
	aria-label={m.crew_chat_capture_viewer_title()}
>
	<button class="backdrop" tabindex="-1" aria-hidden="true" onclick={onclose}></button>
	<header>
		<span class="caption">{current.label}</span>
		<span class="pos">{m.crew_chat_capture_viewer_position({ index: index + 1, total: items.length })}</span>
		<button bind:this={closeBtn} class="icon" aria-label={m.common_action_close()} onclick={onclose}>
			<X size={18} aria-hidden="true" />
		</button>
	</header>
	<button
		class="nav prev"
		aria-label={m.crew_chat_capture_previous()}
		disabled={index === 0}
		onclick={() => go(index - 1)}
	>
		<ChevronLeft size={22} aria-hidden="true" />
	</button>
	<div class="stage">
		{#await image}
			<span class="busy" role="status" aria-label={m.crew_chat_capture_loading({ label: current.label })}
			></span>
		{:then img}
			<div class="shot"><BlobImg bytes={img.bytes} mime={img.mime} alt={current.label} /></div>
		{:catch}
			<span class="busy" role="alert">{m.crew_chat_capture_failed({ label: current.label })}</span>
		{/await}
	</div>
	<button
		class="nav next"
		aria-label={m.crew_chat_capture_next()}
		disabled={index === items.length - 1}
		onclick={() => go(index + 1)}
	>
		<ChevronRight size={22} aria-hidden="true" />
	</button>
</div>

<style>
	.viewer {
		position: fixed;
		inset: 0;
		z-index: var(--cover-z);
		display: grid;
		grid-template-columns: auto 1fr auto;
		grid-template-rows: auto 1fr;
		align-items: center;
		gap: 8px 12px;
		padding: 12px 16px 20px;
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-surface-base) 94%, transparent);
	}
	.backdrop {
		position: absolute;
		inset: 0;
		border: none;
		background: none;
		cursor: default;
	}
	header {
		position: relative;
		grid-column: 1 / -1;
		display: flex;
		align-items: center;
		gap: 12px;
		font-size: 13px;
	}
	/* The viewer covers the window, whose own buttons are drawn over it: left on macOS, right elsewhere (#1591). */
	:global(html:not(.opaque-window)) header {
		padding-left: var(--lights-inset);
	}
	:global(html.custom-chrome) header {
		padding-right: var(--caption-controls);
	}
	.caption {
		font-weight: 600;
	}
	.pos {
		opacity: 0.75;
		margin-right: auto;
	}
	.icon,
	.nav {
		position: relative;
		display: flex;
		align-items: center;
		justify-content: center;
		width: 34px;
		height: 34px;
		border: none;
		border-radius: 50%;
		color: inherit;
		background: color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
		cursor: default;
	}
	.nav:disabled {
		opacity: 0.3;
	}
	.icon:focus-visible,
	.nav:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.stage {
		position: relative;
		align-self: stretch;
		min-height: 0;
		display: flex;
		align-items: flex-start;
		justify-content: center;
		overflow: auto;
	}
	/* A full-page capture is taller than the screen: it scrolls inside the stage. */
	.shot {
		max-width: 100%;
	}
	.shot :global(img) {
		width: auto;
		height: auto;
		max-width: 100%;
		border-radius: 6px;
	}
	.busy {
		align-self: center;
		font-size: 13px;
	}
</style>
