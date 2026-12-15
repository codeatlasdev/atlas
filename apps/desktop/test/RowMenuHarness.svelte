<script lang="ts">
	// Test host for a project row's "…" menu (sidebar/RowMenu.svelte) inside the kit's menu, as ProjectHead renders it.
	import RowMore from "#lib/components/RowMore.svelte";
	import RowMenu from "#lib/components/sidebar/RowMenu.svelte";
	import type { ProjectView } from "#lib/api.ts";
	import type { Worktree } from "#lib/stores/workspace.svelte.ts";

	let { p, w }: { p: ProjectView; w: Worktree | undefined } = $props();
</script>

<RowMore label="Menu" class="more">
	{#snippet icon()}…{/snippet}
	<RowMenu {p} {w} />
</RowMore>
