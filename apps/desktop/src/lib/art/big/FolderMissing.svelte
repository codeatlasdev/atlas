<!--
  Project folder missing: an empty pallet on the quay where the cargo stood, a crewmate looking out with a spyglass,
  and the folder drifting away.
-->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 276, y: 66, r: 58 }}>
	<!-- the folder, afloat and drifting off -->
	<path class="foam" d="M216 158h-20M230 166h-26M298 160h22" />
	<g transform="rotate(8 260 140)">
		<path class="paper" d="M238 122h18l7 7h26v30h-51z" />
		<path class="wood" d="M234 134h55l-5 27h-45z" />
	</g>
	<path class="mid-wave" d="M222 160q20-8 40 0t42 0v12h-82z" />
	<Quay from={-4} to={172} />
	<!-- where it stood -->
	<path class="timber" d="M22 144h62M28 136h50" />
	<path class="seam" d="M34 136v8M52 136v8M70 136v8" />
	<Mate x={126} y={120} size={50} mood="worried" />
	<!-- the spyglass -->
	<path class="timber" d="M142 112l26-8" />
	<path class="rail" d="M166 105l12-4" />
</Stage>

<style>
	.mid-wave {
		fill: color-mix(in oklab, var(--ca-semantic-info) 24%, var(--ca-surface-base));
	}
</style>
