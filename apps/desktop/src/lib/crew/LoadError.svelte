<!-- A read that failed: a plain sentence and Retry; the tool's own words (ssh, hostd) are folded under Details. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { RotateCw } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	let { message, detail, retry }: { message: string; detail: string; retry: () => void } = $props();
</script>

<div class="load-error" role="alert">
	<p>{message}</p>
	<Button size="sm" variant="outlined" onclick={retry}>
		{#snippet leading()}<RotateCw size={14} />{/snippet}
		{m.common_action_retry()}
	</Button>
	<details>
		<summary>{m.common_details()}</summary>
		<p class="ca-selectable">{detail}</p>
	</details>
</div>

<style>
	.load-error {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		padding: 8px 14px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	p {
		margin: 0;
		overflow-wrap: anywhere;
	}
</style>
