<script lang="ts">
	/** "Move to folder" in the menu of a chat or a crewmate: the folders, out of the one it is in, or a new one. */
	import { FolderInput, FolderMinus, FolderPlus } from "@lucide/svelte";
	import {
		DropdownMenuItem,
		DropdownMenuSeparator,
		DropdownMenuSub,
		DropdownMenuSubTrigger,
	} from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { folders } from "./folders.svelte.ts";

	let { root, item, name }: { root: string; item: string; name?: string | undefined } = $props();

	const here = $derived(folders.holding(root, item));
</script>

{#if folders.supported}
	<DropdownMenuSub>
		{#snippet trigger()}
			<DropdownMenuSubTrigger>
				{#snippet icon()}<FolderInput size={14} />{/snippet}
				{m.folders_move_to()}
			</DropdownMenuSubTrigger>
		{/snippet}
		{#each folders.of(root) as f (f.id)}
			{#if f.id !== here?.id}
				<DropdownMenuItem onclick={() => void folders.put(root, item, f.id)}>{f.name}</DropdownMenuItem>
			{/if}
		{/each}
		{#if here}
			<DropdownMenuItem onclick={() => void folders.put(root, item, null, name)}>
				{#snippet icon()}<FolderMinus size={14} />{/snippet}
				{m.folders_move_out()}
			</DropdownMenuItem>
		{/if}
		{#if folders.of(root).length}<DropdownMenuSeparator />{/if}
		<DropdownMenuItem onclick={() => void folders.create(root, item)}>
			{#snippet icon()}<FolderPlus size={14} />{/snippet}
			{m.folders_new()}
		</DropdownMenuItem>
	</DropdownMenuSub>
{/if}
