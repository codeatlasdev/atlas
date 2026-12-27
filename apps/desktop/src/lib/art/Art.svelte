<!--
  The picture of a state (docs/desktop-art.md): `<Art scene="folder-missing" />`, usually as the `art` of an
  `EmptyState`. This is the box alone; the drawings (`ArtFill.svelte`) are fetched on first use. In a place narrower
  than 280px it draws the small mark instead of the scene.
-->
<script lang="ts" module>
	let loading: Promise<typeof import("./ArtFill.svelte")> | undefined;
</script>

<script lang="ts">
	import type { SceneName } from "./scenes.ts";

	/** `lg` a whole screen, `md` a pane, `sm` the mark alone (a row, a popover, a narrow sidebar). */
	let { scene, size = "md" }: { scene: SceneName; size?: "lg" | "md" | "sm" } = $props();

	// Not `{#await}`: the box is there at once and the drawing fills it in.
	let Fill = $state.raw<(typeof import("./ArtFill.svelte"))["default"]>();
	void (loading ??= import("./ArtFill.svelte")).then((mod) => (Fill = mod.default));
</script>

<span class="atlas-art {size}" data-art={scene}>
	{#if Fill}<Fill {scene} {size} />{/if}
</span>

<style>
	.atlas-art {
		display: block;
		container-type: inline-size;
		width: 100%;
		flex: none;
	}
	/* The kit sizes its own scenes; ours carry their own width and follow the slot. */
	:global(.ca-empty__scene:has(> .atlas-art)) {
		inline-size: 100%;
	}
</style>
