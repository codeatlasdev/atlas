<!-- The computer's memory as one whole: who holds each part, and what is free. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import { bytes } from "./machine.ts";
	import { KIND_COLOR, kindLabel, type Memory } from "./owners.ts";

	let { memory, short = false }: { memory: Memory; short?: boolean } = $props();

	const label = (kind: Memory["segments"][number]["kind"]) =>
		kind === "free" ? m.panel_memory_free() : kindLabel(kind);
	const spoken = $derived(memory.segments.map((s) => `${label(s.kind)} ${bytes(s.bytes)}`).join(", "));
</script>

<div class="memory">
	<div class="head">
		<span>{m.panel_kpis_memory()}</span>
		{#if memory.total != null}<span class="total">{bytes(memory.total)}</span>{/if}
	</div>
	<div class="bar" class:short role="img" aria-label={spoken}>
		{#each memory.segments as s (s.kind)}
			<span
				class="part"
				class:free={s.kind === "free"}
				style:flex-basis="{s.width}%"
				style:background-color={s.kind === "free" ? undefined : KIND_COLOR[s.kind]}
				title="{label(s.kind)}: {bytes(s.bytes)}"
			></span>
		{/each}
	</div>
	<ul class="legend">
		{#each memory.segments as s (s.kind)}
			<li>
				<span
					class="dot"
					class:free={s.kind === "free"}
					style:background-color={s.kind === "free" ? undefined : KIND_COLOR[s.kind]}
				></span>
				{label(s.kind)}
				{#if !memory.swapped || s.kind === "free"}<b>{bytes(s.bytes)}</b>{/if}
			</li>
		{/each}
	</ul>
	{#if memory.swapped}<p class="note">{m.panel_memory_swapped()}</p>{/if}
</div>

<style>
	.memory {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.head {
		display: flex;
		justify-content: space-between;
		font-size: 13px;
		font-weight: 600;
	}
	.total {
		font-weight: 500;
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
	}
	.bar {
		display: flex;
		gap: 2px;
		height: 26px;
		border-radius: 8px;
		overflow: hidden;
		background: var(--ca-surface-sunken);
	}
	.bar.short {
		outline: 2px solid var(--ca-semantic-error);
		outline-offset: 2px;
	}
	.part {
		flex-shrink: 1;
		min-width: 0;
	}
	.free {
		background: repeating-linear-gradient(135deg, var(--ca-outline-subtle) 0 2px, transparent 2px 6px);
	}
	.part.free {
		flex-grow: 1;
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 14px;
		margin: 0;
		padding: 0;
		list-style: none;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.legend li {
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.legend b {
		font-weight: 600;
		color: var(--ca-text-primary);
		font-variant-numeric: tabular-nums;
	}
	.dot {
		width: 9px;
		height: 9px;
		border-radius: 3px;
	}
	.dot.free {
		border: 1px solid var(--ca-outline-subtle);
	}
	.note {
		margin: 0;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
