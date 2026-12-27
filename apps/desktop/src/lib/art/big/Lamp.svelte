<svelte:options namespace="svg" />

<!-- A lit lantern on its pole, standing on the quay at `x`. -->
<script lang="ts">
	let { x }: { x: number } = $props();
</script>

<g transform="translate({x} 0)">
	<path class="timber" d="M0 148V66q0-8 8-8h6" />
	<path class="stone" d="M6 66h20l-4-8H10z" />
	<path class="flame" d="M9 68h14l-2 18H11z" />
</g>
