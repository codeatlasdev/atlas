<script lang="ts" generics="T extends string">
	/**
	 * A radiogroup of tiles, each a small crewmate wearing the option on top of the current look. Hovering a tile previews
	 * it on the stage without picking it (`onhover`); the arrow keys move and pick (see roving.ts).
	 */
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { roving } from "#lib/crew/editor/roving.ts";
	import type { CrewmateLook } from "#lib/crew/look.ts";

	interface Props {
		label: string;
		options: readonly T[];
		value: T;
		names: Record<T, string>;
		seed: string;
		/** The look a tile shows for `option`. */
		tile: (option: T) => CrewmateLook;
		onpick: (option: T) => void;
		onhover: (option: T | null) => void;
	}

	let { label, options, value, names, seed, tile, onpick, onhover }: Props = $props();
</script>

<div class="grid" role="radiogroup" aria-label={label} use:roving>
	{#each options as o (o)}
		<button
			type="button"
			role="radio"
			class="tile"
			class:on={value === o}
			aria-checked={value === o}
			tabindex={value === o ? 0 : -1}
			onclick={() => onpick(o)}
			onpointerenter={(e) => e.pointerType === "mouse" && onhover(o)}
			onpointerleave={() => onhover(null)}
		>
			<CrewmateFace {seed} look={tile(o)} state="idle" size={56} />
			<span>{names[o]}</span>
		</button>
	{/each}
</div>

<style>
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(84px, 1fr));
		gap: 8px;
		/* Room for a selected tile's ring and its hover lift. */
		padding: 4px;
		margin: -4px;
	}
	.tile {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		padding: 8px 4px 6px;
		border-radius: 12px;
		border: 1.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 11px;
		cursor: pointer;
		transition:
			transform 140ms,
			border-color 140ms,
			background 140ms,
			box-shadow 140ms;
	}
	.tile:hover {
		transform: translateY(-2px);
		border-color: color-mix(in srgb, var(--ca-brand-main) 55%, var(--ca-outline-subtle));
	}
	.tile:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.tile.on {
		border-color: var(--ca-brand-main);
		color: var(--ca-text-primary);
		background: color-mix(in srgb, var(--ca-brand-main) 10%, var(--ca-surface-base));
		box-shadow: 0 0 0 1px var(--ca-brand-main);
	}
	@media (prefers-reduced-motion: reduce) {
		.tile {
			transition: none;
		}
		.tile:hover {
			transform: none;
		}
	}
</style>
