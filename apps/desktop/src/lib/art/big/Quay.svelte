<svelte:options namespace="svg" />

<!-- A stretch of wooden quay from `from` to `to`, its deck at height 148. -->
<script lang="ts">
	let { from, to }: { from: number; to: number } = $props();
	const posts = $derived([from + 34, (from + to) / 2, to - 20]);
	const seams = $derived(Array.from({ length: Math.floor((to - from) / 33) }, (_, i) => from + 24 + i * 33));
</script>

{#each posts as x (x)}<path class="post" d="M{x} 160v52" />{/each}
<path class="wood" d="M{from} 148h{to - from}v16H{from}z" />
{#each seams as x (x)}<path class="seam" d="M{x} 148v16" />{/each}
