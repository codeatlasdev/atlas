<script lang="ts">
	/** Two spaces side by side as the pager keeps them mounted: only the selected worktree's one is live. */
	import PaneTreeHarness from "./PaneTreeHarness.svelte";
	import SpaceKeysHarness from "./SpaceKeysHarness.svelte";

	let { ids }: { ids: string[] } = $props();
</script>

{#each ids as id (id)}
	<SpaceKeysHarness {id}><PaneTreeHarness {id} /></SpaceKeysHarness>
{/each}
