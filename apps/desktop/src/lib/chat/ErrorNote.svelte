<!-- Why a turn failed, in the app's words; the engine's own text is under Details. The place gives the way out. -->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { CircleAlert } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		title,
		detail,
		actions,
	}: { title: string; detail?: string | undefined; actions?: Snippet | undefined } = $props();
</script>

<section class="error" aria-label={title}>
	<div class="top"><span aria-hidden="true"><CircleAlert size={15} /></span><b>{title}</b></div>
	{#if detail}
		<details>
			<summary>{m.common_details()}</summary>
			<pre class="ca-selectable">{detail}</pre>
		</details>
	{/if}
	{@render actions?.()}
</section>

<style>
	.error {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 12px 14px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-error) 26%, transparent);
		border-radius: 12px;
		background: color-mix(in oklab, var(--ca-semantic-error) 8%, var(--ca-surface-raised));
		font-size: 13.5px;
		color: var(--ca-text-primary);
	}
	.top {
		display: flex;
		gap: 10px;
		align-items: center;
		overflow-wrap: anywhere;
	}
	.top span {
		flex: none;
		display: grid;
		color: var(--ca-semantic-error);
	}
	summary {
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	pre {
		margin: 6px 0 0;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		font-family: var(--mono);
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
