<script lang="ts">
	/** One suggestion slot that moves from one offer to the next, as `SpaceView` offers the agents' integrations. */
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import CornerStack from "#lib/shell/CornerStack.svelte";

	let offers = $state(["omp", "claude"]);
	let update = $state(false);
	export const next = () => (offers = offers.slice(1));
	export const updated = () => (update = true);
</script>

<CornerStack />
{#if offers[0]}<CornerNotice id="integration:{offers[0]}" kind="suggestion" title={offers[0]} />{/if}
{#if update}<CornerNotice id="updated" kind="suggestion" title="updated" />{/if}
