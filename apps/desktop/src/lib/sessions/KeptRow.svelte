<script lang="ts">
	/** The row of something with no tab: a closed chat a person kept, or a terminal kept running. One press opens it. */
	import { Ellipsis, SquareTerminal } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";
	import { dragItem } from "#lib/folders/drag.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { AgentState } from "#lib/stores/agents.svelte.ts";
	import "#lib/shell/side/side.css";

	let {
		name,
		agent,
		note,
		status = null,
		item,
		onopen,
		menu,
	}: {
		name: string;
		agent?: string | undefined;
		/** What runs of it, or that nothing does, in a word. */
		note: string;
		status?: AgentState | null;
		/** What a drag of the row carries, for the folders. */
		item?: string | undefined;
		onopen: () => void;
		menu: Snippet;
	} = $props();

	let more: RowMore | undefined = $state();
</script>

<div
	class="kept side-row"
	role="presentation"
	draggable={item ? "true" : undefined}
	ondragstart={item ? dragItem(item) : undefined}
	oncontextmenu={(e) => {
		e.preventDefault();
		if (!fromMenu(e)) more?.openAt(e);
	}}
>
	<button class="go" title={`${name} · ${note}`} onclick={onopen}>
		{#if agent}<AgentLogo {agent} size={14} />{:else}<SquareTerminal size={14} />{/if}
		<span class="name">{name}</span>
		<small class="note">{note}</small>
		{#if status && status !== "idle"}<AgentGlyph state={status} />{/if}
	</button>
	<RowMore label={m.sidebar_work_menu({ name })} class="hover-btn" bind:this={more}>
		{#snippet icon()}<Ellipsis size={14} />{/snippet}
		{@render menu()}
	</RowMore>
</div>

<style>
	.kept {
		display: flex;
		flex: none;
		align-items: center;
		height: 28px;
		margin-left: 14px;
		padding-right: 4px;
	}
	.go {
		display: flex;
		flex: 1;
		align-items: center;
		gap: 7px;
		min-width: 0;
		height: 100%;
		padding: 0 4px 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		/* Closed reads quieter than open, by colour and not by opacity: the contrast stays the theme's. */
		color: var(--ca-text-secondary);
		text-align: left;
		outline: none;
	}
	.go > :global(svg) {
		flex: none;
	}
	.name {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.note {
		flex: none;
		font-size: 10.5px;
	}
	.kept :global(.hover-btn) {
		display: none;
	}
	.kept:hover :global(.hover-btn),
	.kept:focus-within :global(.hover-btn),
	.kept :global(.hover-btn[aria-expanded="true"]) {
		display: inline-flex;
	}
</style>
