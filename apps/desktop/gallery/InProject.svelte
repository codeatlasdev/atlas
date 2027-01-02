<script lang="ts">
	/** A part of the projects window, and what the window shows after a press on it: the page, the worktree, the tab. */
	import type { Component } from "svelte";
	import DeleteDialog from "#lib/components/sidebar/DeleteDialog.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { pr } from "#lib/stores/pr.svelte.ts";
	import { onboarding } from "#lib/onboarding/state.svelte.ts";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	/** `inset`: a section of the page, with the room the page leaves around it. */
	let { part, inset, ...props }: { part: Component<any>; inset?: boolean; [prop: string]: unknown } =
		$props();
	const Part = $derived(part);
	const shown = $derived(
		[
			ws.view,
			store.selected,
			ws.focusedTab(store.selected ?? "")?.id,
			crewNav.panel?.kind,
			crewOnboarding.open && crewOnboarding.mode,
			updates.open && updates.section,
			onboarding.tourOpen,
			onboarding.shortcutsOpen,
			onboarding.helpOpen,
		].join(" / "),
	);
</script>

<div style:padding={inset ? "16px 24px 32px" : undefined} style:display={inset ? undefined : "contents"}>
	<Part {...props} />
</div>
<!-- The app keeps it mounted beside every page: the worktrees section asks through it. -->
<DeleteDialog />
<LazyOpen when={!!pr.createFor} load={() => import("#lib/components/CreatePrDialog.svelte")} />
<p hidden data-shown={shown}></p>
