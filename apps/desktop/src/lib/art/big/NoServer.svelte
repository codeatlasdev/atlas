<!--
  No crew server: on the island the cabinet for it stands empty, and the cable from the ship is not plugged in.
-->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 272, y: 62, r: 62 }}>
	<!-- the island, waiting -->
	<path class="wood" d="M196 178q22-30 72-30t76 30v20H196z" />
	<!-- the cabinet with nothing in it: the server is what is missing -->
	<path class="cabinet" d="M240 76h56v76h-56z" />
	<path class="shelf" d="M248 98h40M248 118h40M248 138h40" />
	<Ship x={10} y={164} scale={0.86}>
		<Mate x={38} y={-10} size={34} tone="success" />
		<Mate x={76} y={-15} size={42} />
	</Ship>
	<!-- the cable, ashore but not plugged: the socket waits on the cabinet -->
	<path class="rope" d="M130 160q34 28 66 6t20-44" />
	<path class="brand" d="M208 108h16v16h-16z" />
	<path class="prong" d="M212 108v-8M220 108v-8" />
	<path class="stone" d="M234 100h8v18h-8z" />
</Stage>

<style>
	.cabinet {
		fill: color-mix(in oklab, var(--ca-surface-base) 70%, transparent);
		stroke: var(--ca-text-primary);
		stroke-width: 2.5;
		stroke-linejoin: round;
		stroke-dasharray: 6 6;
	}
	.shelf {
		stroke: color-mix(in oklab, var(--ca-text-primary) 40%, transparent);
		stroke-width: 2;
		stroke-linecap: round;
	}
	.prong {
		stroke: var(--ca-text-primary);
		stroke-width: 3;
		stroke-linecap: round;
	}
</style>
