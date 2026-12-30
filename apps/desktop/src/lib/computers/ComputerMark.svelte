<!--
	A computer as a screen: the agents working there are lit cells, and the screen says how it is (live, dark and
	dashed when away). The words beside it say the same; this one is seen from across the room.
-->
<script lang="ts">
	import type { Link } from "./types.ts";

	let { link, agents = 0, size = "md" }: { link: Link; agents?: number; size?: "sm" | "md" } = $props();

	const lit = $derived(link === "away" ? 0 : Math.min(agents, 8));
</script>

<svg class="mark {size} {link}" viewBox="0 0 48 36" aria-hidden="true">
	<rect class="screen" x="5" y="2" width="38" height="27" rx="3.5" />
	<path class="base" d="M1 33.5h46" />
	{#each { length: lit } as _, i}
		<rect
			class="cell"
			x={10.5 + (i % 4) * 7.5}
			y={8 + Math.floor(i / 4) * 8.5}
			width="5"
			height="6"
			rx="1.2"
		/>
	{/each}
	{#if link === "away"}
		<path class="gap" d="M18 15.5h4m4 0h4" />
	{/if}
</svg>

<style>
	.mark {
		width: 48px;
		height: 36px;
		flex: none;
		fill: none;
		stroke-width: 1.6;
		stroke-linecap: round;
	}
	.sm {
		width: 20px;
		height: 15px;
		stroke-width: 3;
	}
	.screen,
	.base {
		stroke: var(--ca-text-secondary);
	}
	.screen {
		fill: color-mix(in oklab, var(--ca-semantic-success) 9%, transparent);
	}
	.cell {
		fill: var(--ca-semantic-success);
	}
	.connecting .screen,
	.update_needed .screen {
		stroke: var(--ca-semantic-warning);
		fill: color-mix(in oklab, var(--ca-semantic-warning) 10%, transparent);
	}
	.away .screen {
		stroke: var(--ca-semantic-error);
		stroke-dasharray: 3 3;
		fill: none;
	}
	.gap {
		stroke: var(--ca-semantic-error);
	}
</style>
