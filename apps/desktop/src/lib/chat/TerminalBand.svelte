<!-- What was done in the terminal while the chat was away, as one line that unfolds. -->
<script lang="ts">
	import { ChevronRight, SquareTerminal } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		band,
		open,
		ontoggle,
	}: { band: { turns: number; files: number }; open: boolean; ontoggle: () => void } = $props();
</script>

<button type="button" class="band" aria-expanded={open} onclick={ontoggle}>
	<SquareTerminal size={13} aria-hidden="true" />
	<span>{m.chat_finish_terminal_turns({ count: band.turns })}</span>
	{#if band.files}<span>· {m.chat_files({ count: band.files })}</span>{/if}
	<span class="chev" class:open aria-hidden="true"><ChevronRight size={13} /></span>
</button>

<style>
	.band {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 6px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		font: inherit;
		font-size: 12.5px;
		text-align: left;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.band:hover {
		color: var(--ca-text-primary);
	}
	.chev {
		display: grid;
		transition: transform var(--dur-fast) var(--ease);
	}
	.chev.open {
		transform: rotate(90deg);
	}
</style>
