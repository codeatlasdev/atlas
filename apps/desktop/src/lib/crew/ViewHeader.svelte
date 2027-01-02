<script lang="ts">
	/**
	 * ViewHeader — the header band every Crew view shares (Board, Needs you, Organization), in the order of every header
	 * of the main column: what this is (`start`), then its controls (`end`), after the notifications bell. It is the
	 * window's drag band at the title row's height (app.css `--title-pad` + `--title-row`). It begins with the way back
	 * to a hidden sidebar and to where the person came from.
	 */
	import type { Snippet } from "svelte";
	import BackButton from "#lib/shell/BackButton.svelte";
	import NotificationsBell from "#lib/shell/NotificationsBell.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";

	let { start, end, place }: { start?: Snippet; end?: Snippet; place?: string } = $props();
</script>

<header class="view-head" data-tauri-drag-region>
	<div class="start"><ShowSidebar /><BackButton beside={place} />{@render start?.()}</div>
	<div class="end"><NotificationsBell />{@render end?.()}</div>
</header>

<style>
	.view-head {
		height: calc(var(--title-pad) + var(--title-row));
		box-sizing: border-box;
		padding: var(--title-pad) var(--view-head-inset, 16px) 0;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
	}
	/* Windows and Linux: no traffic lights to clear, so no band above the row; the caption buttons sit over its right end. */
	:global(html.opaque-window) .view-head {
		height: 36px;
		padding-top: 0;
	}
	:global(html.custom-chrome) .view-head {
		padding-right: max(var(--view-head-inset, 16px), var(--caption-controls, 0px));
	}
	.start,
	.end {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
	}
	.start :global(h2) {
		margin: 0;
		font-size: 14px;
		font-weight: 650;
	}
	.end {
		justify-content: flex-end;
	}
</style>
