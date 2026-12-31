<!-- A crew server's own mark: a server in outline, tinted by its hue, never the filled tile of a project. -->
<script lang="ts">
	import { Server } from "@lucide/svelte";
	import { hueOf } from "#lib/shell/space.ts";

	let { id, size = 22 }: { id: string; size?: number } = $props();
</script>

<span class="server-face" style:--hue={hueOf(id)} style:--s="{size}px">
	<Server size={Math.round(size * 0.6)} />
</span>

<style>
	.server-face {
		/* The hue, toned by the theme's text so it reads on light and dark. */
		--tint: color-mix(in oklab, oklch(0.66 0.16 var(--hue)) 75%, var(--ca-text-primary));
		display: grid;
		place-items: center;
		box-sizing: border-box;
		width: var(--s);
		height: var(--s);
		border: 1.5px solid var(--tint);
		border-radius: 50%;
		background: color-mix(in oklab, var(--tint) 16%, transparent);
		color: var(--tint);
	}
</style>
