<!-- Update failed: the crane's rope has snapped and the new cargo is in the water. -->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 250, y: 64, r: 54 }}>
	<!-- the cargo, gone in -->
	<g transform="rotate(24 256 176)">
		<path class="wood" d="M232 154h50v44h-50z" />
		<path class="trim" d="M257 154v44M232 172h50" />
	</g>
	<path class="splash" d="M222 176q-10-16-4-26M236 164q-4-14 4-22M292 168q12-12 10-26M304 184q14-6 20-18" />
	<path class="mid-wave" d="M214 184q22-9 44 0t46 0v16h-90z" />
	<Quay from={-4} to={176} />
	<!-- the crane and its broken rope -->
	<path class="timber" d="M98 148V46M98 52l140-10M98 96l52-47" />
	<path class="rope" d="M238 42v34l-7 10M238 76l5 12M238 76v14" />
	<Mate x={52} y={122} size={50} mood="worried" />
	<Mate x={142} y={126} size={40} tone="info" mood="worried" />
</Stage>

<style>
	.splash {
		fill: none;
		stroke: color-mix(in oklab, var(--ca-text-primary) 55%, transparent);
		stroke-width: 3;
		stroke-linecap: round;
	}
	.mid-wave {
		fill: color-mix(in oklab, var(--ca-semantic-info) 24%, var(--ca-surface-base));
	}
</style>
