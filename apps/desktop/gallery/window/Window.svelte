<script lang="ts">
	/**
	 * The whole window as the person sees it: the app's own sidebar and main column (`routes/(app)`), over a story's
	 * backend. For the pictures and the film of the website (`shoot.ts`), never judged as a scene.
	 */
	import LeftDock from "#lib/shell/LeftDock.svelte";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import Page from "../../src/routes/(app)/+page.svelte";

	const accent = $derived(shell.active ? shell.accent(shell.active.id) : undefined);
	const tint = $derived(shell.active ? shell.tint(shell.active.id) : undefined);
</script>

<div class="app">
	<LeftDock {accent} />
	<main class="content">
		<div class="space-wash" aria-hidden="true" style:--space-tint={tint}></div>
		<div class="space-view"><Page /></div>
	</main>
	<!-- macOS draws these over the page. -->
	{#if docks.sidebar}<div class="lights" aria-hidden="true"><i></i><i></i><i></i></div>{/if}
</div>

<style>
	.lights {
		position: absolute;
		top: 21px;
		left: 19px;
		z-index: 50;
		display: flex;
		gap: 8px;
	}
	.lights i {
		width: 14px;
		height: 14px;
		border-radius: 50%;
		background: #ff5f57;
	}
	.lights i:nth-child(2) {
		background: #febc2e;
	}
	.lights i:nth-child(3) {
		background: #28c840;
	}
	/* The kit's own audit is for who writes the screen. */
	:global(ca-x-audit) {
		display: none;
	}
</style>
