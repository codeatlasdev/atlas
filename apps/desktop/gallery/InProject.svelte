<script lang="ts">
	/** A part of the projects window, and what the window shows after a press on it: the page, the worktree, the tab. */
	import type { Component } from "svelte";
	import DeleteDialog from "#lib/components/sidebar/DeleteDialog.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { part, ...props }: { part: Component<any>; [prop: string]: unknown } = $props();
	const Part = $derived(part);
	const shown = $derived(
		[
			ws.view,
			store.selected,
			ws.focusedTab(store.selected ?? "")?.id,
			crewNav.panel?.kind,
			crewOnboarding.open && crewOnboarding.mode,
		].join(" / "),
	);
</script>

<Part {...props} />
<!-- The app keeps it mounted beside every page: the worktrees section asks through it. -->
<DeleteDialog />
<p hidden data-shown={shown}></p>
