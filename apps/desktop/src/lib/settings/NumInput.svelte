<script lang="ts">
	import { TextField } from "@codeatlasdev/ui";

	/**
	 * Small number box with a unit. Commits on change/blur; an empty or invalid entry
	 * is sent as NaN so the setting falls back to its default.
	 */
	let {
		value,
		unit,
		label,
		onchange,
	}: { value: number; unit?: string; label: string; onchange: (v: number) => void } = $props();

	let text = $derived(String(value));
</script>

<!-- The unit sits inside the box, after the value: the box grows by the unit, so the digits always fit. -->
<TextField
	class="num"
	size="sm"
	width="calc(72px + {unit?.length ?? 0}ch)"
	inputmode="decimal"
	aria-label={label}
	value={text}
	onchange={(v) => onchange(v.trim() === "" ? NaN : Number(v.trim()))}
>
	{#snippet trailing()}{#if unit}<span class="unit">{unit}</span>{/if}{/snippet}
</TextField>

<style>
	:global(.ca-tf.num input) {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}
	.unit {
		font-size: 12px;
		line-height: 1;
	}
</style>
