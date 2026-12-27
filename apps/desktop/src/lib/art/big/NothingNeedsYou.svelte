<!-- Nothing needs you: a calm day, sails furled, the crew asleep on deck. -->
<script lang="ts">
	import Mate from "./Mate.svelte";
	import Ship from "./Ship.svelte";
	import Stage from "./Stage.svelte";
</script>

<Stage light={{ x: 270, y: 58, r: 70 }}>
	<circle class="flame" cx="270" cy="58" r="17" />
	<path class="shine" d="M248 146h46M238 158h66M256 170h30" />
	<Ship x={62} y={160} scale={1.1} furled>
		<!-- the hammock -->
		<path class="rope" d="M8-44q26 34 56 0" />
		<Mate x={36} y={-31} size={28} tone="info" mood="resting" />
		<Mate x={82} y={-14} size={40} mood="resting" />
		<Mate x={116} y={-9} size={32} tone="success" mood="resting" />
	</Ship>
</Stage>
