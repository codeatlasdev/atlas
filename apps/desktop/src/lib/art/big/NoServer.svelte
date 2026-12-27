<!--
  No crew server: the ship carries one, the island has only the stones for its house and a bare flagpole.
-->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 272, y: 62, r: 62 }}>
	<!-- the island, waiting -->
	<path class="wood" d="M196 178q22-30 72-30t76 30v20H196z" />
	<path class="timber" d="M304 150V84" />
	<path class="stone" d="M222 140h22v12h-22zM248 140h22v12h-22zM236 127h22v12h-22z" />
	<Ship x={10} y={164} scale={0.86}>
		<!-- the server on deck, to be set ashore -->
		<path class="stone" d="M106-40h30v40h-30z" />
		<path class="rail" d="M112-30h18M112-20h18M112-10h18" />
		<Mate x={38} y={-10} size={34} tone="success" />
		<Mate x={76} y={-15} size={42} />
	</Ship>
</Stage>
