<script lang="ts">
	/** The one look of a folder in a list: a person's folder, and a crew server's group. */
	import { Folder, FolderOpen } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import HeldSign from "#lib/shell/side/HeldSign.svelte";
	import type { Held } from "#lib/shell/side/held.ts";
	import { colorOf, iconOf } from "./look.ts";
	import "#lib/shell/side/side.css";

	let {
		name,
		open,
		ontoggle,
		color,
		icon,
		count,
		held,
		aside,
		menu,
	}: {
		name: string;
		open: boolean;
		ontoggle: () => void;
		color?: string | undefined;
		icon?: string | undefined;
		/** How many it holds, said while it is closed. */
		count?: number;
		/** What it keeps out of sight while closed. */
		held?: Held | undefined;
		/** A word beside the name: a state, a server. */
		aside?: Snippet;
		menu?: Snippet;
	} = $props();

	const Drawing = $derived(icon && icon !== "folder" ? iconOf(icon) : open ? FolderOpen : Folder);
</script>

<div class="folder side-row" data-holds={(!open && held?.current) || undefined}>
	<button class="go" aria-expanded={open} onclick={ontoggle}>
		<span class="drawing" style:color={colorOf(color)}
			>{#if Drawing}<Drawing size={13} />{/if}</span
		>
		<span class="name">{name}</span>
		{@render aside?.()}
		{#if !open}<HeldSign {held} />{/if}
		{#if !open && count}<span class="side-count">{count}</span>{/if}
	</button>
	{@render menu?.()}
</div>

<style>
	.folder {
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
		color: var(--ca-text-primary);
		text-align: left;
		outline: none;
	}
	.drawing {
		display: inline-flex;
		flex: none;
		color: var(--ca-text-secondary);
	}
	/* These two drawings sit high in their box. */
	.drawing :global(:is(.lucide-bug, .lucide-folder-open, .lucide-rocket)) {
		translate: 0 0.75px;
	}
	.name {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 600;
	}
	.side-count {
		margin-left: 0;
	}
	.folder :global(.hover-btn) {
		display: none;
	}
	.folder:hover :global(.hover-btn),
	.folder:focus-within :global(.hover-btn),
	.folder :global(.hover-btn[aria-expanded="true"]) {
		display: inline-flex;
	}
</style>
