<script lang="ts">
	/**
	 * ViewHeader — the header band every Crew view shares (Board, Needs you, Organization): the window's drag band at
	 * the title row's height (app.css `--window-pad` + `--title-row`, the same as the IDE sidebar's first row), with the
	 * full `ViewSwitcher` centred in it. Centred on the view's own pane, so it sits at the same x and y in every view
	 * (Chat shows it on hover at the same spot: CrewViewBar). The Board, which hides the list, pads it back in so the x
	 * is the same there too. A view puts its title in `start` and its own controls in
	 * `end`; both are equal-width columns, so they never push the switcher off the centre.
	 */
	import type { Snippet } from "svelte";
	import ViewSwitcher from "#lib/crew/ViewSwitcher.svelte";

	let { start, end }: { start?: Snippet; end?: Snippet } = $props();
</script>

<header class="view-head" data-tauri-drag-region>
	<div class="start">{@render start?.()}</div>
	<ViewSwitcher />
	<div class="end">{@render end?.()}</div>
</header>

<style>
	.view-head {
		height: calc(var(--window-pad) + var(--title-row));
		box-sizing: border-box;
		padding: var(--window-pad) var(--view-head-inset, 24px) 0;
		flex: none;
		display: grid;
		grid-template-columns: 1fr auto 1fr;
		align-items: center;
		gap: 12px;
	}
	/* The Board hides the crewmate list and fills the window: pad the list's width back in on the left, so the switcher
	   keeps the x it has in the views that sit beside the list (CrewViewBar `--crew-center`). */
	:global(:root:has(.col-left[hidden])) .view-head {
		padding-left: calc(var(--view-head-inset, 24px) + var(--crew-sidebar-w, 270px));
	}
	/* Windows and Linux: no traffic lights to clear, so no band above the row; the caption buttons sit over its right end. */
	:global(html.opaque-window) .view-head {
		height: 36px;
		padding-top: 0;
	}
	:global(html.custom-chrome) .view-head {
		padding-right: max(var(--view-head-inset, 24px), var(--caption-controls, 0px));
	}
	.start,
	.end {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
	}
	.end {
		justify-content: flex-end;
	}
</style>
