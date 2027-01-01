<script lang="ts">
	// The sidebar's shape: hidden, it is armed (`active`) and peeks; pinned, it is a column and arms nothing.
	import EdgePeek from "#lib/shell/EdgePeek.svelte";
	import { docks } from "#lib/stores/docks.svelte.ts";
</script>

<EdgePeek size={340} label="Sidebar" pinned={docks.sidebar} active={!docks.sidebar}>
	{#snippet children()}<p>panel</p>{/snippet}
</EdgePeek>
