<!-- Why nothing can be sent, over the message box, with the way out. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";

	let {
		title,
		action,
		onaction,
	}: { title: string; action?: string | undefined; onaction?: (() => void) | undefined } = $props();
</script>

<div class="blocked" role="status">
	<span>{title}</span>
	{#if action && onaction}<Button size="sm" onclick={onaction}>{action}</Button>{/if}
</div>

<style>
	.blocked {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px 12px;
		border-radius: 12px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 26%, transparent);
		background: color-mix(in oklab, var(--ca-semantic-warning) 8%, var(--ca-surface-raised));
		font-size: 13px;
	}
</style>
