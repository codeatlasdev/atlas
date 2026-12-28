<svelte:options namespace="svg" />

<!-- The crew's ship: `x`, `y` is the left end of its deck; `children` are who and what is aboard. -->
<script lang="ts">
	import type { Snippet } from "svelte";

	let {
		x,
		y,
		scale = 1,
		furled = false,
		children,
	}: { x: number; y: number; scale?: number; furled?: boolean; children?: Snippet } = $props();
</script>

<g transform="translate({x} {y}) scale({scale})">
	<path class="timber" d="M64 16V-116" />
	{#if furled}
		<path class="timber" d="M28-92h72" />
		<path class="sail" d="M32-90h64q-4 13-16 11-8 8-18 0-10 8-18 0-10 2-12-11z" />
	{:else}
		<path class="sail" d="M69-108q48 26 42 76H69zM59-100q-36 26-40 68h40z" />
	{/if}
	<path class="brand" d="M64-116h24l-7 7 7 7H64z" />
	{@render children?.()}
	<path class="wood" d="M0 0h144l-22 34q-4 6-12 6H32q-8 0-12-6z" />
	<path class="rail" d="M0 0h144" />
	<path class="trim" d="M14 18h116" />
</g>
