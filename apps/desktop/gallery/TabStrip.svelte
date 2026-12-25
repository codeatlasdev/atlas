<script lang="ts">
	/** The first tab group of a worktree, fed from the workspace the way `Workbench` feeds it. */
	import TabGroupView from "#lib/components/panes/TabGroupView.svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { id }: { id: string } = $props();
	let group = $derived(ws.focusedGroup(id));
</script>

{#if group}<TabGroupView groupId={group.id} />{/if}
