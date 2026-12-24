<script lang="ts" module>
	/** The load the next mounted page waits for. */
	export const next: { load: Promise<unknown> } = { load: Promise.resolve() };
</script>

<script lang="ts">
	import { onMount } from "svelte";
	import { useHold } from "#lib/settings/hold.ts";

	const hold = useHold();
	onMount(() => hold(next.load));
</script>

<p>the page</p>
