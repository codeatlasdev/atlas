<script lang="ts">
	/** The real corner column beside a real kit dialog with another one inside it, and notices the test adds. */
	import { Dialog } from "@codeatlasdev/ui";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import CornerStack from "#lib/shell/CornerStack.svelte";

	type Item = { id: string; kind: "toast" | "alert" | "suggestion"; count?: number };
	let { onpress, ontime }: { onpress: (id: string) => void; ontime: (id: string, runs: boolean) => void } =
		$props();
	let items = $state<Item[]>([]);
	let outer = $state(false);
	let inner = $state(false);
	let mounted = $state(true);
	export const set = (next: Item[]) => (items = next);
	export function open(o: boolean, i = false) {
		outer = o;
		inner = i;
	}
	/** The screen that owns the dialog goes away with the dialog still open. */
	export const drop = () => (mounted = false);
	export const isOpen = () => [outer, inner];
</script>

<CornerStack />
{#each items as it (it.id)}
	<CornerNotice
		id={it.id}
		kind={it.kind}
		title={it.id}
		count={it.count}
		onpause={() => ontime(it.id, false)}
		onresume={() => ontime(it.id, true)}
	>
		{#snippet actions()}<button class="act" data-for={it.id} onclick={() => onpress(it.id)}>Act</button
			>{/snippet}
	</CornerNotice>
{/each}
{#if mounted}
	<Dialog bind:open={outer} title="outer">
		<p>outer body</p>
		<Dialog bind:open={inner} title="inner"><p>inner body</p></Dialog>
	</Dialog>
{/if}
