<!-- No project: the crew is aboard and ready, sails furled, and the chart on the quay is still blank. -->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 268, y: 56, r: 62 }}>
	<Ship x={6} y={162} scale={0.82} furled>
		<Mate x={34} y={-10} size={34} tone="success" />
		<Mate x={72} y={-15} size={42} />
		<Mate x={110} y={-9} size={32} tone="info" />
	</Ship>
	<Quay from={162} to={344} />
	<!-- the blank chart on its stand, with nothing but a compass -->
	<path class="timber" d="M206 148l12-30M302 148l-12-30" />
	<path class="paper" d="M188 48h132v80H188z" />
	<path class="rail" d="M184 48h140M184 128h140" />
	<path
		class="ink"
		d="M254 66l6 16 16 6-16 6-6 16-6-16-16-6 16-6zM254 62v-4M254 118v-4M228 88h-4M284 88h-4"
	/>
</Stage>
