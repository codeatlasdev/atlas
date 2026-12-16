<!--
	A message that folds by how tall it renders: past `max` px it is cut with a fade and a "Show more" under it (never by
	counting lines, which let a reply of a few long paragraphs through and folded one of many short lines). What it holds
	grows and shrinks (a reply being written, an image loading), so the height is watched, not read once.
-->
<script lang="ts">
	import { ChevronDown, ChevronUp } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		open,
		ontoggle,
		max = 360,
		text,
		children,
	}: {
		open: boolean;
		ontoggle: (open: boolean) => void;
		max?: number;
		/** Typed lines (a request), shown as they were typed: line breaks and runs of spaces stay. Given as a prop, not as
		 *  children, so the template's own whitespace can never end up in the text. */
		text?: string;
		children?: Snippet;
	} = $props();

	let inner = $state<HTMLElement | undefined>();
	let tall = $state(false);
	// A little slack: a message a few pixels over the limit is shown whole, folding it would hide almost nothing.
	const SLACK = 48;

	$effect(() => {
		const el = inner;
		if (!el) return;
		const measure = () => (tall = el.scrollHeight > max + SLACK);
		measure();
		if (typeof ResizeObserver === "undefined") return;
		const watch = new ResizeObserver(measure);
		watch.observe(el);
		return () => watch.disconnect();
	});
</script>

<div class="foldable">
	<div
		class="fold"
		class:clamped={tall && !open}
		style:--fold-max="{max}px"
		style:--fold-white-space={text !== undefined ? "pre-wrap" : undefined}
	>
		<div bind:this={inner} class="fold-body">
			{#if text !== undefined}{text}{:else}{@render children?.()}{/if}
		</div>
	</div>
	{#if tall}
		<button type="button" class="fold-toggle" aria-expanded={open} onclick={() => ontoggle(!open)}>
			{open ? m.crew_chat_task_reply_show_less() : m.crew_chat_task_reply_show_more()}
			{#if open}<ChevronUp size={12} aria-hidden="true" />{:else}<ChevronDown
					size={12}
					aria-hidden="true"
				/>{/if}
		</button>
	{/if}
</div>

<style>
	/* What it holds keeps its own white space (a prompt is pre-wrap); the markup around it adds none. */
	.foldable {
		white-space: normal;
	}
	.fold-body {
		white-space: var(--fold-white-space, normal);
	}
	.fold.clamped {
		max-height: var(--fold-max);
		overflow: hidden;
		mask-image: linear-gradient(to bottom, #000 calc(100% - 56px), transparent);
	}
	.fold-toggle {
		display: inline-flex;
		align-items: center;
		gap: 2px;
		font-size: 11.5px;
		color: var(--ca-brand-main);
		background: none;
		border: none;
		padding: 2px 0;
		margin-top: 2px;
		cursor: default;
	}
	.fold-toggle:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
		border-radius: 4px;
	}
</style>
