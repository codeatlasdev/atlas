<script lang="ts">
	/** A chat a person kept, or one still working, whose tab is closed. One press opens it with the same session. */
	import { DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import { chatItem, folders } from "#lib/folders/folders.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { showChat } from "#lib/projectChat/chats.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { KeptChat } from "./chats.svelte.ts";
	import { endChat } from "./end.ts";
	import KeptRow from "./KeptRow.svelte";

	let { chat, root }: { chat: KeptChat; root: string } = $props();

	const item = $derived(chatItem(chat.conversation));
	const name = $derived(chat.title || m.sidebar_kept_chat());
	const pinned = $derived(folders.isPinned(root, item));
	const kept = $derived(pinned || !!folders.holding(root, item));
	const note = $derived(
		chat.state === "working"
			? m.sidebar_kept_working()
			: chat.state === "waiting"
				? m.sidebar_kept_waiting()
				: chat.state === "idle"
					? m.sidebar_kept_idle()
					: m.sidebar_kept_closed(),
	);

	/** Where it works: its worktree when Atlas knows it, else the project's main checkout. */
	function open() {
		const at =
			ws.doc.worktrees.find((w) => !w.hostId && w.path === chat.cwd) ??
			store.projects.find((p) => p.root === root);
		if (!at) return;
		ws.view = "worktree";
		store.selected = at.id;
		ws.select(at.id);
		showChat(at.id, chat.agent, chat.conversation);
	}
</script>

<KeptRow {name} agent={chat.agent} {note} status={chat.state ?? null} {item} onopen={open}>
	{#snippet menu()}
		<DropdownMenuItem onclick={open}>{m.common_action_open()}</DropdownMenuItem>
		{#if folders.supported}
			<DropdownMenuItem onclick={() => void folders.pin(root, item, !pinned, name)}>
				{pinned ? m.sidebar_unpin() : m.sidebar_pin()}
			</DropdownMenuItem>
			<Lazy load={() => import("#lib/folders/MoveToFolder.svelte")} props={{ root, item, name }}>
				{#snippet pending()}<DropdownMenuItem disabled>{m.folders_move_to()}</DropdownMenuItem>{/snippet}
			</Lazy>
		{/if}
		{#if chat.state}
			<DropdownMenuItem onclick={() => void endChat(chat, name)}>{m.sidebar_end()}</DropdownMenuItem>
		{/if}
		{#if kept}
			<DropdownMenuSeparator />
			<DropdownMenuItem onclick={() => void folders.forget(root, item, name)}>
				{m.sidebar_forget()}
			</DropdownMenuItem>
		{/if}
	{/snippet}
</KeptRow>
