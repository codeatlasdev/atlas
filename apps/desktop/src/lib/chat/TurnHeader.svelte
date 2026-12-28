<!-- A turn's header (T1): "Working for 12s", then how it ended and how long it took. -->
<script lang="ts">
	import type { Header } from "./view.ts";
	import { headerText } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let { header }: { header: Header } = $props();
	const clock = tickWhile(() => header.state === "working");
</script>

<div class="head" data-state={header.state}>{headerText(header, clock.now)}</div>

<style>
	.head {
		padding: 2px 0 4px;
		font-size: 12px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.head[data-state="failed"] {
		color: var(--ca-semantic-error);
	}
</style>
