<!--
	A crewmate's face beside text: `size` is the face itself, centred in a box of that size. The drawing leaves room above
	the head for a hat, so on its own it sits low and reads smaller than what stands beside it.
-->
<script lang="ts">
	import type { ComponentProps } from "svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";

	let { size, ...face }: ComponentProps<typeof CrewmateFace> & { size: number } = $props();

	// The body is a circle of 412 in a box of 608, its centre 0.63 of the way down.
	const drawn = $derived(size / (412 / 608));
</script>

<span class="mark" style:width="{size}px" style:height="{size}px">
	<span style:left="{(size - drawn) / 2}px" style:top="{size / 2 - drawn * 0.63}px">
		<CrewmateFace {...face} size={drawn} />
	</span>
</span>

<style>
	.mark {
		position: relative;
		display: inline-block;
		flex: none;
	}
	.mark > span {
		position: absolute;
	}
</style>
