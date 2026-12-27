<!--
  Server unreachable: the crew's ship on this side of a fog bank, the port with its servers lost behind it. The dashed
  way to the port stops at the fog.
-->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 286, y: 70, r: 48 }}>
	<!-- the port behind the fog: the lighthouse and the server house -->
	<path class="stone" d="M278 158l5-80h14l5 80zM234 112h34v46h-34zM308 124h26v34h-26z" />
	<path class="alarm" d="M280 78h20l-10-13zM284 80h12v9h-12z" />
	<path class="led" d="M242 122h.1M242 136h.1M242 150h.1" />
	<path class="slot" d="M250 122h12M250 136h12M250 150h12" />
	<!-- the fog, three banks -->
	<path class="fog back" d="M196 96c6-14 26-14 32-3 10-12 34-8 34 7 16-4 26 6 22 16H198c-14-2-14-18-2-20z" />
	<path
		class="fog"
		d="M178 138c2-16 24-20 34-9 8-18 40-18 46 2 14-10 36-2 34 12 14-4 26 4 24 14H180c-16-1-18-18-2-19z"
	/>
	<path
		class="fog front"
		d="M190 172c4-12 22-14 30-5 10-12 34-10 38 4 16-8 34 0 34 10h-100c-12 0-12-9-2-9z"
	/>
	<!-- the way there, broken -->
	<path class="route" d="M168 176q10 5 18-4" />
	<path class="tear" d="M190 160l12 12m0-12l-12 12" />
	<Ship x={20} y={156}>
		<Mate x={38} y={-10} size={34} tone="success" mood="worried" />
		<Mate x={72} y={-15} size={42} mood="worried" />
		<Mate x={107} y={-9} size={32} tone="info" mood="worried" />
	</Ship>
</Stage>

<style>
	.led {
		stroke: var(--ca-semantic-error);
		stroke-width: 5;
		stroke-linecap: round;
	}
	.slot {
		stroke: var(--ca-surface-base);
		stroke-width: 3;
		stroke-linecap: round;
	}
	.fog {
		fill: color-mix(in oklab, var(--ca-text-secondary) 40%, var(--ca-surface-base));
		opacity: 0.82;
	}
	.back {
		opacity: 0.55;
	}
	.front {
		opacity: 0.92;
	}
	.route {
		fill: none;
		stroke: color-mix(in oklab, var(--ca-text-primary) 75%, transparent);
		stroke-width: 2.5;
		stroke-linecap: round;
		stroke-dasharray: 4 7;
	}
</style>
