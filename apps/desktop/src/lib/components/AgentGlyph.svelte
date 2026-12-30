<script lang="ts">
	import { Spinner } from "@codeatlasdev/ui";
	import { Check } from "@lucide/svelte";
	import type { AgentState } from "#lib/stores/agents.svelte.ts";
	import { agentStateLabel } from "#lib/agentState.ts";

	let { state }: { state: AgentState | null } = $props();
</script>

{#if state}
	<span class="g {state}" title={agentStateLabel(state)}>
		{#if state === "working"}<Spinner
				size={11}
			/>{:else if state === "waiting" || state === "blocked"}?{:else if state === "done"}<Check
				size={11}
			/>{:else}<i class="dot"></i>{/if}
	</span>
{/if}

<style>
	.g {
		width: 14px;
		flex-shrink: 0;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		font-size: 11px;
		font-weight: 800;
		color: var(--ca-text-disabled);
	}
	/* Drawn, not a letter: a bullet sits where its font puts it, not on the middle of the line. */
	.dot {
		width: 4px;
		height: 4px;
		border-radius: 50%;
		background: currentColor;
	}
	/* The mark's lowest point is above its box's edge. */
	.done :global(svg) {
		position: relative;
		top: 0.5px;
	}
	.waiting,
	.blocked {
		color: var(--ca-semantic-warning);
	}
	.done {
		color: var(--ca-semantic-success);
	}
	.working {
		color: var(--ca-brand-main);
	}
</style>
