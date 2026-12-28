<!--
  The picture of a state (docs/desktop-art.md): `<Art scene="folder-missing" />`, usually as the `art` of an
  `EmptyState`. This is the box alone, at its final size, so nothing under it moves when the drawings (`ArtFill.svelte`,
  fetched on first use) arrive. In a place narrower than 280px it draws the small mark instead of the scene.
-->
<script lang="ts" module>
	/** The states a whole screen can be: at `lg` they get a scene with planes and light instead of the line drawing. */
	const WHOLE = [
		"no-project",
		"no-agents",
		"folder-missing",
		"config-broken",
		"no-server",
		"server-unreachable",
		"nothing-needs-you",
		"update-done",
		"update-failed",
	] as const;
	export type Whole = (typeof WHOLE)[number];

	let loading: Promise<typeof import("./ArtFill.svelte")> | undefined;
</script>

<script lang="ts">
	import type { SceneName } from "./scenes.ts";

	/** `lg` a whole screen, `md` a pane, `sm` the mark alone (a row, a popover, a narrow sidebar). */
	let { scene, size = "md" }: { scene: SceneName; size?: "lg" | "md" | "sm" } = $props();

	// Not `{#await}`: the box is there at once and the drawing fills it in.
	let Fill = $state.raw<(typeof import("./ArtFill.svelte"))["default"]>();
	void (loading ??= import("./ArtFill.svelte")).then(
		(mod) => (Fill = mod.default),
		// The picture is decoration: its box stays, and the next one asks again.
		() => (loading = undefined),
	);
	const whole = $derived(size === "lg" && (WHOLE as readonly string[]).includes(scene));
</script>

<span class="atlas-art {size}" data-art={scene}>
	<!-- A caller whose state just left its picture hands over nothing for an instant, before its block goes. -->
	{#if scene}
		{#if size !== "sm"}<span class="wide" class:whole
				>{#if Fill}<Fill {scene} {whole} mark={false} />{/if}</span
			>{/if}
		<span class="narrow"
			>{#if Fill}<Fill {scene} {whole} mark />{/if}</span
		>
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
	.wide.whole {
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
