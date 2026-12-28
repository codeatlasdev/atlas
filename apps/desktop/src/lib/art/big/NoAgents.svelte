<!--
  No agents: the harbour at dusk, ready and empty. The lantern is lit, the rope is coiled, the two mooring posts hold
  nothing, a buoy with a plus waits in the berth, and far out a crewmate is on the way.
-->
<script lang="ts">
	import Lamp from "./Lamp.svelte";
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 104, y: 78, r: 76 }}>
	<!-- the boat arriving, far away -->
	<g transform="translate(46 -8)">
		<path class="foam" d="M224 140h-18M230 146h-30" />
		<path class="timber" d="M258 130V92" />
		<path class="sail" d="M262 96q22 12 20 30h-20zM254 100q-16 12-18 26h18z" />
		<Mate x={244} y={124} size={17} tone="success" />
		<path class="wood" d="M230 130h56l-9 12h-36z" />
	</g>
	<!-- the light on the water -->
	<path class="shine" d="M84 176h52M76 188h66M92 200h38" />
	<!-- the empty mooring -->
	<path class="post" d="M196 210v-52M308 210v-52" />
	<path class="rail" d="M192 158h8M304 158h8" />
	<path class="rope" d="M196 164q4 18 22 20M308 164q-2 14-14 18" />
	<!-- the buoy in the berth: bring one here -->
	<path class="timber" d="M252 176v-24" />
	<circle class="brand" cx="252" cy="138" r="17" />
	<path class="plus" d="M252 130v16M244 138h16" />
	<path class="alarm" d="M236 190q2-16 16-16t16 16z" />
	<path class="foam" d="M224 193h18M262 193h18" />
	<Quay from={-4} to={166} />
	<Lamp x={88} />
	<!-- a bollard and the coiled rope -->
	<path class="stone" d="M144 148v-15a8 8 0 0 1 16 0v15z" />
	<path
		class="rope"
		d="M24 144a20 5 0 1 0 40 0a20 5 0 1 0-40 0M31 140a13 4 0 1 0 26 0a13 4 0 1 0-26 0M64 144q30 4 80-8"
	/>
</Stage>

<style>
	.plus {
		stroke: var(--ca-surface-base);
		stroke-width: 4;
		stroke-linecap: round;
	}
</style>
