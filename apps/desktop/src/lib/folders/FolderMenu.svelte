<script lang="ts">
	/** The menu of one folder: its name, its look, its place, and deleting it. */
	import { ArrowDown, ArrowUp, MessagesSquare, Palette, Pencil, Shapes, Trash2 } from "@lucide/svelte";
	import {
		DropdownMenuItem,
		DropdownMenuRadioGroup,
		DropdownMenuRadioItem,
		DropdownMenuSeparator,
		DropdownMenuSub,
		DropdownMenuSubTrigger,
	} from "@codeatlasdev/ui";
	import { channels } from "#lib/channels/channels.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { folders, type Folder } from "./folders.svelte.ts";
	import { colors, icons } from "./look.ts";

	let { root, folder }: { root: string; folder: Folder } = $props();

	const all = $derived(folders.of(root));
	const at = $derived(all.findIndex((f) => f.id === folder.id));
</script>

{#if channels.supported && folder.items.length}
	<DropdownMenuItem onclick={() => channels.create(root, folder.items, folder.name)}>
		{#snippet icon()}<MessagesSquare size={14} />{/snippet}
		{m.folders_talk_to_all()}
	</DropdownMenuItem>
{/if}
<DropdownMenuItem onclick={() => void folders.rename(root, folder)}>
	{#snippet icon()}<Pencil size={14} />{/snippet}
	{m.common_action_rename()}
</DropdownMenuItem>
<DropdownMenuSub>
	{#snippet trigger()}
		<DropdownMenuSubTrigger>
			{#snippet icon()}<Palette size={14} />{/snippet}
			{m.folders_color()}
		</DropdownMenuSubTrigger>
	{/snippet}
	<DropdownMenuRadioGroup
		value={folder.color ?? "gray"}
		onValueChange={(color) => void folders.update(root, folder.id, { color })}
	>
		{#each colors as c (c.id)}
			<DropdownMenuRadioItem value={c.id} closeOnSelect>
				<span class="swatch" style:background={c.css} aria-hidden="true"></span>
				{c.label()}
			</DropdownMenuRadioItem>
		{/each}
	</DropdownMenuRadioGroup>
</DropdownMenuSub>
<DropdownMenuSub>
	{#snippet trigger()}
		<DropdownMenuSubTrigger>
			{#snippet icon()}<Shapes size={14} />{/snippet}
			{m.folders_drawing()}
		</DropdownMenuSubTrigger>
	{/snippet}
	<DropdownMenuRadioGroup
		value={folder.icon ?? "folder"}
		onValueChange={(icon) => void folders.update(root, folder.id, { icon })}
	>
		{#each icons as i (i.id)}
			<DropdownMenuRadioItem value={i.id} closeOnSelect>
				<span class="drawing" aria-hidden="true"><i.icon size={14} /></span>
				{i.label()}
			</DropdownMenuRadioItem>
		{/each}
	</DropdownMenuRadioGroup>
</DropdownMenuSub>
{#if at > 0}
	<DropdownMenuItem onclick={() => void folders.update(root, folder.id, { position: at - 1 })}>
		{#snippet icon()}<ArrowUp size={14} />{/snippet}
		{m.folders_move_up()}
	</DropdownMenuItem>
{/if}
{#if at >= 0 && at < all.length - 1}
	<DropdownMenuItem onclick={() => void folders.update(root, folder.id, { position: at + 1 })}>
		{#snippet icon()}<ArrowDown size={14} />{/snippet}
		{m.folders_move_down()}
	</DropdownMenuItem>
{/if}
<DropdownMenuSeparator />
<DropdownMenuItem variant="destructive" onclick={() => void folders.remove(root, folder)}>
	{#snippet icon()}<Trash2 size={14} />{/snippet}
	{m.folders_delete()}
</DropdownMenuItem>

<style>
	.swatch {
		display: inline-block;
		width: 10px;
		height: 10px;
		margin-right: 8px;
		border-radius: 50%;
	}
	.drawing {
		display: inline-flex;
		margin-right: 8px;
		vertical-align: -2px;
	}
</style>
