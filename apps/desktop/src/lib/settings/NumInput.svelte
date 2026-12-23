<script lang="ts">
	import FieldInput from "./FieldInput.svelte";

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

<!-- The unit sits inside the box: beside it, a field with a unit ended short of the edge every other control ends on. -->
<label style:--unit="{unit?.length ?? 0}ch">
	<FieldInput
		class={unit ? "num unit" : "num"}
		inputmode="decimal"
		aria-label={label}
		value={text}
		onchange={(e) => {
			const v = e.currentTarget.value.trim();
			onchange(v === "" ? NaN : Number(v));
		}}
	/>
	{#if unit}<span>{unit}</span>{/if}
</label>

<style>
	label {
		display: inline-grid;
		align-items: center;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	label > :global(*) {
		grid-area: 1 / 1;
	}
	span {
		justify-self: end;
		margin-right: 8px;
		pointer-events: none;
	}
</style>
