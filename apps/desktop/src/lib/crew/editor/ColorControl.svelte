<script lang="ts">
	/**
	 * One colour of the look: the current colour with its hex, the curated palette, a custom picker and, once it was
	 * changed, a way back to the piece's own colour. Hovering a swatch previews it on the stage (`onhover`); a swatch click
	 * or the end of a picker drag is a `final` pick (the stage reacts), a drag in progress is not (it only recolours).
	 */
	import { Popover } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import { RotateCcw } from "@lucide/svelte";
	import { SWATCHES } from "#lib/crew/editor/palette.ts";
	import { roving } from "#lib/crew/editor/roving.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		/** Visible name ("Main", "Eye color"). */
		label: string;
		/** Accessible name of the group, when `label` alone is ambiguous ("Hat: main color"). */
		name?: string;
		/** The colour as drawn now (#rrggbb). */
		value: string;
		/** Changed from the piece's own colour: shows the way back. */
		painted?: boolean;
		onpick: (hex: string, final: boolean) => void;
		onreset?: () => void;
		/** A swatch under the pointer, or `null` when it leaves. */
		onhover?: (hex: string | null) => void;
	}

	let { label, name = label, value, painted = false, onpick, onreset, onhover }: Props = $props();

	const current = $derived(value.toLowerCase());
	const inPalette = $derived(SWATCHES.some((s) => s.hex === current));

	// The custom colour is picked in a popover: a drag recolours as it goes, the last colour is the final pick when it closes.
	let dragged = $state<string | null>(null);
	function picked(hex: string) {
		dragged = hex;
		onpick(hex, false);
	}
	function settle(open: boolean) {
		if (open || dragged === null) return;
		onpick(dragged, true);
		dragged = null;
	}
</script>

<div class="color">
	<div class="head">
		<span class="dot" style:background={value} aria-hidden="true"></span>
		<span class="label">{label}</span>
		<code class="hex">{current}</code>
		{#if painted && onreset}
			<button
				type="button"
				class="reset"
				aria-label={m.crew_workspace_editor_reset_color()}
				title={m.crew_workspace_editor_reset_color()}
				onclick={onreset}
			>
				<RotateCcw size={12} />
			</button>
		{/if}
	</div>
	<div class="swatches" role="radiogroup" aria-label={name} use:roving>
		{#each SWATCHES as s, i (s.hex)}
			{@const on = current === s.hex}
			<button
				type="button"
				role="radio"
				class="sw"
				class:on
				aria-checked={on}
				aria-label={s.label}
				title={s.label}
				tabindex={on || (!inPalette && i === 0) ? 0 : -1}
				style:background={s.hex}
				onclick={() => onpick(s.hex, true)}
				onpointerenter={(e) => e.pointerType === "mouse" && onhover?.(s.hex)}
				onpointerleave={() => onhover?.(null)}
			></button>
		{/each}
		<Popover
			side="bottom"
			align="start"
			label={m.crew_workspace_crewmate_editor_custom_color()}
			onOpenChange={settle}
		>
			{#snippet triggerChild(props)}
				<button
					type="button"
					{...props}
					class="sw custom"
					class:on={!inPalette}
					aria-label={m.crew_workspace_crewmate_editor_custom_color()}
					title={m.crew_workspace_crewmate_editor_custom_color()}
				></button>
			{/snippet}
			<Lazy
				load={() => import("./CustomColorPicker.svelte")}
				props={{ label: m.crew_workspace_crewmate_editor_custom_color(), value: current, onchange: picked }}
			/>
		</Popover>
	</div>
</div>

<style>
	.color {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		min-height: 20px;
	}
	.dot {
		width: 14px;
		height: 14px;
		flex: none;
		border-radius: 50%;
		box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ca-text-primary) 25%, transparent);
		transition: background 200ms;
	}
	.label {
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.hex {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 11px;
		color: var(--ca-text-tertiary, var(--ca-text-secondary));
	}
	.reset {
		margin-left: auto;
		display: inline-flex;
		padding: 3px;
		border-radius: 6px;
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
		cursor: pointer;
	}
	.reset:hover {
		color: var(--ca-text-primary);
		background: var(--ca-surface-sunken);
	}
	.swatches {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.sw {
		position: relative;
		width: 22px;
		height: 22px;
		flex: none;
		padding: 0;
		border-radius: 50%;
		border: 0;
		box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ca-text-primary) 22%, transparent);
		cursor: pointer;
		transition:
			transform 120ms,
			box-shadow 120ms;
	}
	.sw:hover {
		transform: scale(1.18);
	}
	.sw:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.sw.on {
		box-shadow:
			0 0 0 2px var(--ca-surface-base),
			0 0 0 4px var(--ca-brand-main);
	}
	.custom {
		overflow: hidden;
		background: conic-gradient(red, yellow, lime, cyan, blue, magenta, red);
	}
	@media (prefers-reduced-motion: reduce) {
		.sw,
		.dot {
			transition: none;
		}
		.sw:hover {
			transform: none;
		}
	}
</style>
