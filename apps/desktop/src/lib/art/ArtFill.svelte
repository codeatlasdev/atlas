<!--
  What is inside an `Art` box: the drawings. A separate module so that none of it is read at startup; `Art.svelte`
  fetches it the first time a picture is on screen.
-->
<script lang="ts" module>
	import type { Component } from "svelte";
	import type { Whole } from "./Art.svelte";

	/** The states a whole screen can be: they get a scene with planes and light instead of the line drawing. */
	const BIG: Record<Whole, () => Promise<{ default: Component }>> = {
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

	/** `mark`: the small one, drawn in a narrow place; else the scene, `whole` when it is a screen's own. */
	let { scene, whole, mark }: { scene: SceneName; whole: boolean; mark: boolean } = $props();

	let big = $state.raw<{ scene: string; view: Component }>();
	$effect(() => {
		const wanted = scene;
		if (whole && !mark)
			void BIG[wanted as Whole]().then((mod) => (big = { scene: wanted, view: mod.default }));
	});
</script>

{#if SCENES[scene]}
	{#if mark}
		<Drawing scene={SCENES[scene]} part="mark" />
	{:else if whole}
		{#if big?.scene === scene}
			{@const View = big.view}
			<View />
		{/if}
	{:else}
		<Drawing scene={SCENES[scene]} part="stage" />
	{/if}
{/if}
