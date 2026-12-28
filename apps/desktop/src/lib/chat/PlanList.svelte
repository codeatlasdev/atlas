<!-- The agent's checklist inside its turn (T9). -->
<script lang="ts">
	import { Check, Circle, CircleDot } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import type { PlanItem } from "./wire.ts";

	let { items }: { items: PlanItem[] } = $props();
</script>

<ul aria-label={m.chat_plan()}>
	{#each items as item, i (i)}
		<li data-status={item.status} aria-current={item.status === "active" ? "step" : undefined}>
			<span aria-hidden="true">
				{#if item.status === "done"}<Check size={13} />{:else if item.status === "active"}<CircleDot
						size={13}
					/>{:else}<Circle size={13} />{/if}
			</span>
			<span class="text">{item.text}</span>
		</li>
	{/each}
</ul>

<style>
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		font-size: 13px;
	}
	li {
		display: flex;
		align-items: baseline;
		gap: 10px;
		padding: 2px 0;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	li > span:first-child {
		flex: none;
		display: grid;
		place-items: center;
		width: 16px;
		align-self: flex-start;
		margin-top: 4px;
	}
	li[data-status="active"] {
		color: var(--ca-text-primary);
		font-weight: 500;
	}
	li[data-status="active"] > span:first-child {
		color: var(--chat-accent);
	}
	li[data-status="done"] > span:first-child {
		color: var(--ca-semantic-success);
	}
</style>
