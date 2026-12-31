<script lang="ts">
	/** `PaneTree` fed from the workspace the way `Workbench` feeds it (PaneTree.test.ts). */
	import PaneTree from "#lib/components/panes/PaneTree.svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { id }: { id: string } = $props();
	let layout = $derived(ws.doc.layouts[ws.home(id)]);
</script>

{#if layout}<PaneTree {layout} worktreeId={id} />{/if}
