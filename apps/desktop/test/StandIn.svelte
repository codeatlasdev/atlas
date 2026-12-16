<script lang="ts">
	// A neighbour of the component under test, reduced to the props it received (a screen another suite owns).
	let { name, props }: { name: string; props: Record<string, unknown> } = $props();
</script>

<div class="stand-in" data-name={name}>
	{JSON.stringify(props, (_k, v) => (typeof v === "function" ? "fn" : v))}
</div>
