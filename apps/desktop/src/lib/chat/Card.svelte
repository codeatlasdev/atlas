<!-- The frame of anything that waits for the person: the loudest thing in the thread, and it stands still. -->
<script lang="ts">
	import { Hand } from "@lucide/svelte";
	import type { Snippet } from "svelte";

	let { title, children }: { title: string; children: Snippet } = $props();
</script>

<section class="card" aria-label={title} data-card>
	<h3><span aria-hidden="true"><Hand size={15} /></span>{title}</h3>
	{@render children()}
</section>

<style>
	.card {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 14px 16px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 30%, transparent);
		border-radius: 18px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 7%, var(--ca-surface-raised));
	}
	h3 {
		display: flex;
		align-items: baseline;
		gap: 10px;
		margin: 0;
		font-size: 15px;
		line-height: 1.4;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	h3 span {
		flex: none;
		align-self: center;
		display: grid;
		color: var(--ca-semantic-warning);
	}
</style>
