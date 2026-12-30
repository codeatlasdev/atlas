<!--
	Where a message is on its way: handed to the engine, read, answered. The line between the two names fills that far;
	broken and red when it will not arrive. The word beside it says the same.
-->
<script lang="ts">
	import type { MailView } from "./view.ts";

	let { step, tone }: { step: MailView["step"]; tone: MailView["tone"] } = $props();
</script>

<svg class="route {tone}" viewBox="0 0 54 10" aria-hidden="true">
	{#if step < 0}
		<path class="line" d="M2 5h18M34 5h18" />
		<path class="cross" d="M24 2l6 6M30 2l-6 6" />
	{:else}
		<path class="line" d="M2 5h50" />
		<path class="done" d="M2 5h{Math.min(step, 3) * 16.6}" />
		{#each [1, 2, 3] as s}
			<circle class:on={step >= s} cx={2 + s * 16.6} cy="5" r="2.6" />
		{/each}
		{#if step === 0}<circle class="wait" cx="3" cy="5" r="2.8" />{/if}
	{/if}
</svg>

<style>
	.route {
		width: 54px;
		height: 10px;
		flex: none;
		fill: var(--ca-surface-raised);
		stroke-width: 1.5;
		stroke-linecap: round;
		color: var(--ca-text-secondary);
	}
	.warning {
		color: var(--ca-semantic-warning);
	}
	.info {
		color: var(--ca-brand-main);
	}
	.success {
		color: var(--ca-semantic-success);
	}
	.error {
		color: var(--ca-semantic-error);
	}
	.line {
		stroke: var(--ca-outline-default);
		fill: none;
	}
	.done,
	.cross {
		stroke: currentColor;
		fill: none;
	}
	circle {
		stroke: var(--ca-outline-default);
	}
	circle.on,
	circle.wait {
		stroke: currentColor;
		fill: currentColor;
	}
</style>
