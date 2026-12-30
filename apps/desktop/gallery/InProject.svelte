<script lang="ts">
	/** A part of the projects window, and what the window shows after a press on it: the page, the worktree, the tab. */
	import type { Component } from "svelte";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { part, ...props }: { part: Component<any>; [prop: string]: unknown } = $props();
	const Part = $derived(part);
	const shown = $derived([ws.view, store.selected, ws.focusedTab(store.selected ?? "")?.id].join(" / "));
</script>

<Part {...props} />
<p hidden data-shown={shown}></p>
