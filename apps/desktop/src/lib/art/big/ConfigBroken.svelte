<!-- Broken configuration: the chart torn in two, a worried crewmate holding each half. -->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Quay from "./Quay.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 170, y: 76, r: 72 }}>
	<Quay from={-4} to={344} />
	<g transform="rotate(-6 118 96)">
		<path class="paper" d="M70 44h92l-12 22 14 18-16 20 12 18-8 20H70z" />
		<path class="ink" d="M84 64h48M96 80h44M96 96h30M84 112h50M96 128h24" />
	</g>
	<g transform="rotate(6 222 98)">
		<path class="paper" d="M182 46h88v96h-92l8-20-12-18 16-20-14-18z" />
		<path class="ink" d="M200 66h50M208 82h36M208 98h46M196 114h40M208 130h30" />
	</g>
	<path class="tear" d="M172 40l-10 22 14 18-16 20 12 18-10 22" />
	<Mate x={58} y={126} size={46} mood="worried" />
	<Mate x={284} y={126} size={46} tone="info" mood="worried" />
</Stage>
