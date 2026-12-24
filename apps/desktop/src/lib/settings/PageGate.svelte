<script lang="ts">
	import { onMount, type Component } from "svelte";
	import { provideHold } from "./hold.ts";

	let { page }: { page: Component } = $props();
	const Page = $derived(page);

	/** A host that never answers does not leave the page blank: it shows what it has after this long. */
	const CAP_MS = 1000;
	const loads: Promise<unknown>[] = [];
	let ready = $state(false);
	provideHold((load) => loads.push(load));

	// The children's `onMount` ran before this one: every first load is in the list.
	onMount(() => {
		if (!loads.length) {
			ready = true;
			return;
		}
		const show = () => (ready = true);
		const cap = setTimeout(show, CAP_MS);
		void Promise.allSettled(loads).then(show);
		return () => clearTimeout(cap);
	});
</script>

<div class="gate" style:visibility={ready ? null : "hidden"}>
	<Page />
</div>

<style>
	/* No box of its own: the page's blocks stay items of the settings column. */
	.gate {
		display: contents;
	}
	.gate > :global(*) {
		flex-shrink: 0;
	}
</style>
