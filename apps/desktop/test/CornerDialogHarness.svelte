<script lang="ts">
	/** The real corner column beside a real kit dialog with another one inside it. */
	import { Dialog } from "@codeatlasdev/ui";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import CornerStack from "#lib/shell/CornerStack.svelte";

	let { onpress }: { onpress: () => void } = $props();
	let outer = $state(false);
	let inner = $state(false);
	export function open(o: boolean, i = false) {
		outer = o;
		inner = i;
	}
	let mounted = $state(true);
	/** The screen that owns the dialog goes away with the dialog still open. */
	export const drop = () => (mounted = false);
	export const isOpen = () => [outer, inner];
</script>

<CornerStack />
<CornerNotice id="t" kind="toast" title="Deleted">
	{#snippet actions()}<button class="undo" onclick={onpress}>Undo</button>{/snippet}
</CornerNotice>
{#if mounted}<Dialog bind:open={outer} title="outer">
		<p>outer body</p>
		<Dialog bind:open={inner} title="inner"><p>inner body</p></Dialog>
	</Dialog>{/if}
