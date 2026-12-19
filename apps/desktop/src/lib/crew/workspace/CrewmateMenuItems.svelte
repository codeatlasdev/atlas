<script lang="ts">
	/**
	 * CrewmateMenuItems: the one menu of a crewmate, the items of every surface that offers it (the row's "…", a
	 * right-click on the row, the first mate and the chat header). Message, profile, rename, look, mode, first mate,
	 * the status actions the server allows and delete. Each choice goes through `handleContextAction`.
	 */
	import {
		Archive,
		FolderInput,
		ArchiveRestore,
		Bell,
		MessageSquare,
		Palette,
		Pause,
		Pencil,
		Play,
		ShieldCheck,
		Star,
		StarOff,
		Trash2,
		UserRound,
	} from "@lucide/svelte";
	import {
		DropdownMenuItem,
		DropdownMenuRadioGroup,
		DropdownMenuRadioItem,
		DropdownMenuSeparator,
		DropdownMenuSub,
		DropdownMenuSubTrigger,
	} from "@codeatlasdev/ui";
	import type { Crewmate, PermissionMode } from "#lib/crew.ts";
	import { modeLabel, modeLocked, modeOf, selectableModes } from "#lib/crew/permissionMode.ts";
	import { type ContextAction, handleContextAction, handleMode } from "#lib/crew/workspace/actions.svelte.ts";
	import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
	import { follows } from "#lib/crew/follows.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { moveToGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, crewmate }: { hostKey: string; crewmate: Crewmate } = $props();

	const actions = $derived(crew.statusActionsOf(hostKey, crewmate));
	const isFirstMate = $derived(firstMate.is(hostKey, crewmate.id));
	const mode = $derived(modeOf(crewmate));
	const modes = $derived(selectableModes(crew.policyOf(hostKey)));
	/** A server that has groups can move a crewmate between them. */
	const hasGroups = $derived((crew.servers.find((h) => h.key === hostKey)?.groups?.length ?? 0) > 0);

	// A member follows how a crewmate's tasks end; the owner's menu has no such item.
	$effect(() => void follows.load(hostKey));
	const followKey = $derived(`crewmate:${crewmate.id}`);

	const run = (action: ContextAction) => void handleContextAction(hostKey, crewmate.id, action);
</script>

<DropdownMenuItem onclick={() => run("message")}>
	{#snippet icon()}<MessageSquare size={14} />{/snippet}
	{m.crew_nav_menu_message()}
</DropdownMenuItem>
<DropdownMenuItem onclick={() => run("profile")}>
	{#snippet icon()}<UserRound size={14} />{/snippet}
	{m.crew_nav_menu_profile()}
</DropdownMenuItem>
<DropdownMenuItem onclick={() => run("rename")}>
	{#snippet icon()}<Pencil size={14} />{/snippet}
	{m.common_action_rename()}
</DropdownMenuItem>
<DropdownMenuItem onclick={() => run("look")}>
	{#snippet icon()}<Palette size={14} />{/snippet}
	{m.crew_nav_menu_customize_look()}
</DropdownMenuItem>
{#if follows.offered(hostKey)}
	<DropdownMenuItem onclick={() => void follows.toggle(hostKey, followKey)}>
		{#snippet icon()}<Bell size={14} />{/snippet}
		{follows.has(hostKey, followKey) ? m.crew_chat_follow_off() : m.crew_chat_follow_on()}
	</DropdownMenuItem>
{/if}
<DropdownMenuSub disabled={modeLocked(crewmate)}>
	{#snippet trigger()}
		<DropdownMenuSubTrigger>
			{#snippet icon()}<ShieldCheck size={14} />{/snippet}
			{m.crew_nav_menu_mode()}
		</DropdownMenuSubTrigger>
	{/snippet}
	<DropdownMenuRadioGroup
		value={mode}
		onValueChange={(next) => void handleMode(hostKey, crewmate, next as PermissionMode)}
	>
		{#each modes as option (option)}
			<DropdownMenuRadioItem value={option} closeOnSelect>{modeLabel(option)}</DropdownMenuRadioItem>
		{/each}
	</DropdownMenuRadioGroup>
</DropdownMenuSub>

{#if hasGroups}
	<DropdownMenuItem onclick={() => void moveToGroup(hostKey, crewmate.id)}>
		{#snippet icon()}<FolderInput size={14} />{/snippet}
		{m.crew_nav_menu_move_to_group()}
	</DropdownMenuItem>
{/if}

<DropdownMenuSeparator />
<DropdownMenuItem onclick={() => run("first_mate")}>
	{#snippet icon()}
		{#if isFirstMate}<StarOff size={14} />{:else}<Star size={14} />{/if}
	{/snippet}
	{isFirstMate ? m.crew_nav_menu_remove_first_mate() : m.crew_nav_menu_make_first_mate()}
</DropdownMenuItem>
{#each actions as act (act)}
	<DropdownMenuItem onclick={() => run(act)}>
		{#snippet icon()}
			{#if act === "pause"}<Pause size={14} />
			{:else if act === "archive"}<Archive size={14} />
			{:else if act === "restore"}<ArchiveRestore size={14} />
			{:else}<Play size={14} />{/if}
		{/snippet}
		{act === "pause"
			? m.crew_status_action_pause()
			: act === "resume"
				? m.crew_status_action_resume()
				: act === "restore"
					? m.crew_status_action_restore()
					: m.crew_status_action_archive()}
	</DropdownMenuItem>
{/each}

<DropdownMenuSeparator />
<DropdownMenuItem variant="destructive" onclick={() => run("delete")}>
	{#snippet icon()}<Trash2 size={14} />{/snippet}
	{m.common_action_delete()}
</DropdownMenuItem>
