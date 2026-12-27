<!--
  The picture of a state (docs/desktop-art.md): `<Art scene="folder-missing" />`, usually as the `art` of an
  `EmptyState`. The drawings are fetched on first use; the box is reserved so nothing moves when they arrive. In a
  place narrower than 280px it draws the small mark instead of the scene.
-->
<script lang="ts" module>
	import type { Component } from "svelte";

	let loading: Promise<[typeof import("./scenes.ts"), typeof import("./Drawing.svelte")]> | undefined;
	const load = () => (loading ??= Promise.all([import("./scenes.ts"), import("./Drawing.svelte")]));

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
	import type { SceneName } from "./scenes.ts";

	/** `lg` a whole screen, `md` a pane, `sm` the mark alone (a row, a popover, a narrow sidebar). */
	let { scene, size = "md" }: { scene: SceneName; size?: "lg" | "md" | "sm" } = $props();

	// Not `{#await}`: the box is there at once and the drawing fills it in.
	let parts = $state.raw<Awaited<ReturnType<typeof load>>>();
	void load().then((loaded) => (parts = loaded));

	const whole = $derived(size === "lg" && scene in BIG);
	let big = $state.raw<{ scene: string; view: Component }>();
	$effect(() => {
		const wanted = scene;
		if (whole) void BIG[wanted]!().then((mod) => (big = { scene: wanted, view: mod.default }));
	});
</script>

<span class="atlas-art {size}" class:whole data-art={scene}>
	<!-- A caller whose state just left its picture hands over nothing for an instant, before its block goes. -->
	{#if parts && parts[0].SCENES[scene]}
		{@const drawn = parts[0].SCENES[scene]}
		{@const Drawing = parts[1].default}
		{#if whole}
			<span class="wide">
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
</span>

<style>
	.atlas-art {
		display: block;
		container-type: inline-size;
		width: 100%;
		flex: none;
	}
	.wide {
		display: block;
		max-width: 184px;
		margin-inline: auto;
		aspect-ratio: 160 / 112;
	}
	.lg .wide {
		max-width: 248px;
	}
	/* As tall as the window allows, 220px to 350px high: the screen is this state's. */
	.whole .wide {
		max-width: calc(clamp(220px, 44vh, 350px) * 340 / 230);
		aspect-ratio: 340 / 230;
	}
	.narrow {
		display: none;
		justify-content: center;
		height: 56px;
	}
	.sm .narrow {
		display: flex;
	}
	/* A narrow place (a 260px side panel) gets the mark, never a squeezed scene. */
	@container (max-width: 279.98px) {
		.atlas-art:not(.sm) .wide {
			display: none;
		}
		.atlas-art:not(.sm) .narrow {
			display: flex;
		}
	}
	/* The kit sizes its own scenes; ours carry their own width and follow the slot. */
	:global(.ca-empty__scene:has(> .atlas-art)) {
		inline-size: 100%;
	}
</style>
