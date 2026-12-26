<script lang="ts">
	/**
	 * The window around one scene: the app's styles, the dialog that asks questions, the toasts, and a boundary that
	 * turns a crash into the card a person would see.
	 */
	import "@codeatlasdev/ui/styles/global.css";
	import "@codeatlasdev/ui/styles/materials.css";
	import "../src/app.css";
	import type { Component } from "svelte";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import CornerStack from "#lib/shell/CornerStack.svelte";
	import { ask } from "#lib/stores/ask.svelte.ts";

	let {
		view,
		props,
		oncrash,
		frame = "",
		inside = [],
	}: {
		frame?: string;
		inside?: string[];
		view: Component<any>;
		props: Record<string, unknown>;
		oncrash: (e: unknown) => void;
	} = $props();
	const View = $derived(view);
	let shown = $state(true);
	/** Leaving the screen and coming back, without reloading the page. */
	export function show(v: boolean) {
		shown = v;
	}
</script>

<main id="scene" class={frame}>
	{#if shown}
		<svelte:boundary onerror={oncrash}>
			{@render wrapped(inside)}
			{#snippet failed(error)}
				<p role="alert">{String(error)}</p>
			{/snippet}
		</svelte:boundary>
	{/if}
</main>
{#snippet wrapped(classes: string[])}
	{#if classes.length}
		<div class={classes[0]}>{@render wrapped(classes.slice(1))}</div>
	{:else}
		<View {...props} />
	{/if}
{/snippet}
<LazyOpen when={!!ask.current} load={() => import("#lib/components/AskDialog.svelte")} />
<CornerStack />

<style>
	main {
		height: 100vh;
		display: flex;
		flex-direction: column;
		min-height: 0;
		overflow: auto;
	}
	/* A column of the workspace (the sidebar) is as tall as the window only inside a row, as in the app. */
	main.frame-row {
		flex-direction: row;
	}
	/* The chat column as CrewmateView lays it out: its ground, and its width centred in the pane. */
	main.frame-chat {
		background: var(--ca-surface-base);
	}
	main.frame-chat > div {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		width: 100%;
		max-width: 1120px;
		margin: 0 auto;
	}
</style>
