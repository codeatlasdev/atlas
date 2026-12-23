<script lang="ts">
	/**
	 * The scrollbar of a GPU terminal scrolled up into its history: a strip over the thumb the renderer draws (so the
	 * drawing stays in step with the text), which takes drags, clicks and keys and tells a screen reader where it is.
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { m } from "#lib/i18n/m.ts";
	import { dragOffset, keyScroll, trackClick } from "./scrollbar.ts";

	let {
		tab,
		offset,
		max,
	}: {
		tab: string;
		/** Lines up from the live bottom. */
		offset: number;
		max: number;
	} = $props();

	let drag: { y: number; from: number; rows: number } | null = null;

	const to = (where: unknown) => void invoke("term_scroll_to", { tab, to: where }).catch(() => {});

	async function onpointerdown(e: PointerEvent) {
		// The slot under the strip would start a selection, and the keyboard would leave the terminal.
		e.preventDefault();
		e.stopPropagation();
		const el = e.currentTarget as HTMLElement;
		el.setPointerCapture(e.pointerId);
		const box = el.getBoundingClientRect();
		const stats = await invoke<Record<string, { rows: number }>>("term_stats");
		const rows = stats[tab]?.rows ?? 24;
		const page = trackClick(e.clientY - box.top, box.height, offset, rows, max);
		if (page) to(page);
		else drag = { y: e.clientY, from: offset, rows };
	}

	function onpointermove(e: PointerEvent) {
		// The button may have gone up while `term_stats` was on its way.
		if (!drag || !(e.buttons & 1)) return;
		const height = (e.currentTarget as HTMLElement).clientHeight;
		to({ offset: dragOffset(drag.from, e.clientY - drag.y, height, drag.rows, max) });
	}

	function onkeydown(e: KeyboardEvent) {
		const where = keyScroll(e.key, offset, max);
		if (!where) return;
		e.preventDefault();
		e.stopPropagation();
		to(where);
	}
</script>

<div
	class="strip"
	role="scrollbar"
	tabindex="0"
	aria-label={m.workbench_term_scrollback()}
	aria-controls="term-{tab}"
	aria-orientation="vertical"
	aria-valuemin={0}
	aria-valuemax={max}
	aria-valuenow={max - offset}
	{onpointerdown}
	{onpointermove}
	onpointerup={() => (drag = null)}
	onpointercancel={() => (drag = null)}
	onmousedown={(e) => e.stopPropagation()}
	{onkeydown}
></div>

<style>
	.strip {
		position: absolute;
		top: 0;
		right: 0;
		bottom: 0;
		width: 10px;
		cursor: default;
		touch-action: none;
	}
	.strip:hover,
	.strip:focus-visible {
		background: color-mix(in srgb, currentColor 12%, transparent);
	}
</style>
