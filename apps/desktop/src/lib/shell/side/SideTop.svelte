<script lang="ts">
	/**
	 * The top of the sidebar: the title band (window drag region, the macOS traffic lights in its left end) and the field
	 * that filters the list below, with the jump key beside it.
	 */
	import { Kbd } from "@codeatlasdev/ui";
	import { Search } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import SearchField from "#lib/components/SearchField.svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { liveShortcut } from "#lib/keymap.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import "./side.css";

	let {
		filter = $bindable(""),
		placeholder,
		jumpLabel,
		onjump,
		actions,
	}: {
		filter?: string;
		placeholder: string;
		jumpLabel: string;
		onjump: () => void;
		/** Buttons at the right end of the title band. */
		actions?: Snippet;
	} = $props();

	const jumpKey = $derived(liveShortcut("atlas::Jump"));
</script>

<div class="band" class:bare={!actions} data-tauri-drag-region>{@render actions?.()}</div>
<div class="find" data-side="search">
	<SearchField
		clearable
		label={m.sidebar_clear_filter()}
		{placeholder}
		bind:value={filter}
		onkeydown={(e) => e.key === "Escape" && ((filter = ""), e.currentTarget.blur())}
	/>
	<Tip label={jumpLabel} command="atlas::Jump" side="bottom">
		{#snippet child(props)}
			<button {...props} class="jump" data-tour="palette" aria-label={jumpLabel} onclick={onjump}>
				{#if jumpKey}<Kbd>{jumpKey}</Kbd>{:else}<Search size={14} />{/if}
			</button>
		{/snippet}
	</Tip>
</div>

<style>
	.band {
		height: calc(var(--title-pad) + var(--title-row));
		box-sizing: border-box;
		padding: var(--title-pad) 10px 0;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 4px;
	}
	/* Windows and Linux: the page's own title row above, no traffic lights to clear. */
	:global(html.opaque-window) .band {
		height: 36px;
		padding-top: 0;
	}
	:global(html.opaque-window) .band.bare {
		height: 10px;
	}
	.find {
		flex: none;
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 0 10px 8px;
	}
	.jump {
		display: inline-flex;
		border: 0;
		background: none;
		padding: 0;
		color: var(--ca-text-secondary);
	}
	/* The keycap is a label of this button: trim its line box to the caps and give the leading back on both sides, as the
	   kit does for its own controls (base.css), and keep its edges equal. Else the label rides above or below the middle
	   by a font-dependent half pixel, which the kit's optical-center audit reports. */
	.jump :global(.ca-kbd) {
		border-bottom-width: var(--ca-border-width);
	}
	@supports (text-box: trim-both cap alphabetic) {
		.jump :global(.ca-kbd) {
			text-box: trim-both cap alphabetic;
			padding-block: 4px;
		}
	}
</style>
