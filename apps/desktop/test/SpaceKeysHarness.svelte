<script lang="ts">
	import { untrack, type Snippet } from "svelte";
	import { provideSpace } from "#lib/shell/spaceKey.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { id, children }: { id: string; children: Snippet } = $props();
	const own = untrack(() => id);
	provideSpace({
		id: own,
		get current() {
			return ws.doc.selected === own;
		},
		get live() {
			return ws.doc.selected === own;
		},
		get worktree() {
			return ws.worktree(own);
		},
		project: null,
	});
</script>

<div class="space-layer" data-space={id}>{@render children()}</div>
