<!-- Update done: the ship is in, the new cargo is ashore, flags are up and the crew is glad. -->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 244, y: 60, r: 66 }}>
	<Ship x={12} y={164} scale={0.86}>
		<Mate x={36} y={-12} size={36} tone="success" />
		<Mate x={88} y={-12} size={36} tone="info" />
	</Ship>
	<Quay from={168} to={344} />
	<!-- bunting between two poles -->
	<path class="timber" d="M184 148V60M324 148V60" />
	<path class="rope" d="M184 62q70 30 140 0" />
	<path class="good" d="M200 68l14 4-10 14zM232 76h15l-8 15zM264 76l15-2-6 15zM294 69l14-6-3 17z" />
	<!-- the new cargo, ashore -->
	<path class="wood" d="M222 106h50v42h-50z" />
	<path class="trim" d="M247 106v42M222 124h50" />
	<Mate x={296} y={128} size={38} />
</Stage>
