<!-- The frame of anything that waits for the person: the loudest thing in the thread, and it stands still. -->
<script lang="ts">
	import { Hand } from "@lucide/svelte";
	import type { Snippet } from "svelte";

	/** `calm`: nothing is at risk (a question), so the frame does not alarm. */
	let { title, calm = false, children }: { title: string; calm?: boolean; children: Snippet } = $props();
</script>

<section class="card" class:calm aria-label={title} data-card>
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
	.calm {
		border: 0.5px solid var(--ca-outline-default);
		background: var(--ca-surface-raised);
	}
	.calm h3 span {
		color: var(--ca-text-secondary);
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
