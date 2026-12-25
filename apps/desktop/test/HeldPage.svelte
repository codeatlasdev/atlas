<script lang="ts" module>
	/** The load the next mounted page waits for. */
	export const next: { load: Promise<unknown> } = { load: Promise.resolve() };
</script>

<script lang="ts">
	import { onMount } from "svelte";
	import { useHold } from "#lib/settings/hold.ts";

	const hold = useHold();
	let loaded = $state(false);
	onMount(() =>
		hold(
			next.load.then(
				() => (loaded = true),
				() => {},
			),
		),
	);
</script>

<p>the page</p>
{#if loaded}<div data-setting="late-row">a row</div>{/if}
