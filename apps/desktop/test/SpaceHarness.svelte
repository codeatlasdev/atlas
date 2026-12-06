<script lang="ts">
	import ServiceGrid from "#lib/panel/ServiceGrid.svelte";
	import { provideSpace } from "#lib/shell/spaceKey.ts";
	import type { ComponentProps } from "svelte";
	import type { Worktree } from "#lib/stores/workspace.svelte.ts";

	/** The space of one worktree (what `SpacePager` provides) around the real service grid. */
	let props: ComponentProps<typeof ServiceGrid> & { worktree: Worktree } = $props();
	provideSpace({
		id: null,
		current: true,
		live: true,
		get worktree() {
			return props.worktree;
		},
		project: null,
	});
</script>

<ServiceGrid
	projectId={props.projectId}
	services={props.services}
	running={props.running}
	tickers={props.tickers}
	colors={props.colors}
	onlogs={props.onlogs}
/>
