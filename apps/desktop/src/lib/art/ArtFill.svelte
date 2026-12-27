<!--
  What is inside an `Art` box: the drawings. A separate module so that none of it is read at startup; `Art.svelte`
  fetches it the first time a picture is on screen.
-->
<script lang="ts" module>
	import type { Component } from "svelte";

	/** The states a whole screen can be: they get a scene with planes and light instead of the line drawing. */
	const BIG: Partial<Record<import("./scenes.ts").SceneName, () => Promise<{ default: Component }>>> = {
		"no-project": () => import("./big/NoProject.svelte"),
		"no-agents": () => import("./big/NoAgents.svelte"),
		"folder-missing": () => import("./big/FolderMissing.svelte"),
		"config-broken": () => import("./big/ConfigBroken.svelte"),
		"no-server": () => import("./big/NoServer.svelte"),
		"server-unreachable": () => import("./big/Unreachable.svelte"),
		"nothing-needs-you": () => import("./big/NothingNeedsYou.svelte"),
		"update-done": () => import("./big/UpdateDone.svelte"),
		"update-failed": () => import("./big/UpdateFailed.svelte"),
	};
</script>

<script lang="ts">
	import Drawing from "./Drawing.svelte";
	import { SCENES, type SceneName } from "./scenes.ts";

	let { scene, size }: { scene: SceneName; size: "lg" | "md" | "sm" } = $props();

	const whole = $derived(size === "lg" && scene in BIG);
	let big = $state.raw<{ scene: string; view: Component }>();
	$effect(() => {
		const wanted = scene;
		if (whole) void BIG[wanted]!().then((mod) => (big = { scene: wanted, view: mod.default }));
	});
</script>

<!-- A caller whose state just left its picture hands over nothing for an instant, before its block goes. -->
{#if SCENES[scene]}
	{@const drawn = SCENES[scene]}
	{#if whole}
		<span class="wide whole">
			{#if big?.scene === scene}
				{@const View = big.view}
				<View />
			{/if}
		</span>
	{:else if size !== "sm"}
		<span class="wide"><Drawing scene={drawn} part="stage" /></span>
	{/if}
	<span class="narrow"><Drawing scene={drawn} part="mark" /></span>
{/if}

<style>
	.wide {
		display: block;
		max-width: 184px;
		margin-inline: auto;
		aspect-ratio: 160 / 112;
	}
	:global(.atlas-art.lg) .wide {
		max-width: 248px;
	}
	/* As tall as the window allows, 220px to 350px high: the screen is this state's. */
	.wide.whole {
		max-width: calc(clamp(220px, 44vh, 350px) * 340 / 230);
		aspect-ratio: 340 / 230;
	}
	.narrow {
		display: none;
		justify-content: center;
		height: 56px;
	}
	:global(.atlas-art.sm) .narrow {
		display: flex;
	}
	/* A narrow place (a 260px side panel) gets the mark, never a squeezed scene. */
	@container (max-width: 279.98px) {
		:global(.atlas-art:not(.sm)) .wide {
			display: none;
		}
		:global(.atlas-art:not(.sm)) .narrow {
			display: flex;
		}
	}
</style>
