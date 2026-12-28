<script lang="ts">
	/** The app's point menu, right-clicked where neither side of the point holds it (#1531). */
	import PointerMenu from "#lib/components/PointerMenu.svelte";

	let { count }: { count: number } = $props();
	let menu: PointerMenu | undefined = $state();
	const items = $derived(
		Array.from({ length: count }, (_, i) => ({ label: `file-${i + 1}.ts`, run: () => {} })),
	);
</script>

<button
	style="position: fixed; top: 50%; left: 40px; translate: 0 -50%"
	onclick={(e) => menu?.openAt(e.clientX, e.clientY)}
	oncontextmenu={(e) => (e.preventDefault(), menu?.openAt(e.clientX, e.clientY))}
>
	shop
</button>
<PointerMenu bind:this={menu} {items} />
