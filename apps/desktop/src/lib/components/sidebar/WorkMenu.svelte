<script lang="ts">
	/** The menu of one conversation or terminal: itself, and the copy it runs in. */
	import { DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import { folders } from "#lib/folders/folders.svelte.ts";
	import { detach } from "#lib/stores/closedTabs.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { revealLabel } from "#lib/keys.ts";
	import { m } from "#lib/i18n/m.ts";
	import { requestClose } from "#lib/shell/closeTab.ts";
	import { promptDialog } from "#lib/stores/ask.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import type { OpenRow } from "#lib/stores/openAgents.ts";
	import { newChat, newTerminal, openEditor, reveal, toggleStack } from "./copyActions.ts";

	let { a, root, item }: { a: OpenRow; root?: string | undefined; item?: string | null } = $props();

	const p = $derived(store.projects.find((x) => x.id === a.at));
	const pinned = $derived(!!root && !!item && folders.isPinned(root, item));

	async function rename() {
		const name = await promptDialog(m.workbench_new_tab_menu_rename_tab(), {
			value: a.name,
			confirmLabel: m.common_action_rename(),
		});
		if (!name) return;
		a.tab.label = name;
		a.tab.customLabel = true;
	}
</script>

<DropdownMenuItem onclick={rename}>{m.common_action_rename()}</DropdownMenuItem>
{#if root && item && folders.supported}
	<DropdownMenuItem onclick={() => void folders.pin(root, item, !pinned, a.name)}>
		{pinned ? m.sidebar_unpin() : m.sidebar_pin()}
	</DropdownMenuItem>
{/if}
{#if root && item && folders.supported}
	<Lazy load={() => import("#lib/folders/MoveToFolder.svelte")} props={{ root, item, name: a.name }}>
		{#snippet pending()}<DropdownMenuItem disabled>{m.folders_move_to()}</DropdownMenuItem>{/snippet}
	</Lazy>
{/if}
<DropdownMenuItem onclick={() => void newChat(a.at, p?.host)}>{m.project_chat_new()}</DropdownMenuItem>
<DropdownMenuItem onclick={() => newTerminal(a.at)}>{m.sidebar_row_menu_new_terminal()}</DropdownMenuItem>
<DropdownMenuItem onclick={() => openEditor(a.at)}>{m.sidebar_row_menu_open_in_editor()}</DropdownMenuItem>
<DropdownMenuItem onclick={() => reveal(a.at)}>{revealLabel()}</DropdownMenuItem>
{#if p?.parent}
	<DropdownMenuItem onclick={() => toggleStack(p)}>
		{p.running ? m.shell_commands_stop_stack() : m.shell_commands_start_stack()}
	</DropdownMenuItem>
{/if}
<DropdownMenuSeparator />
<!-- A terminal is a program: closing ends it, so it can also be kept. A chat goes on by itself. -->
{#if a.tab.pty && !a.tab.watch && !(a.tab.pty in ws.exited)}
	<DropdownMenuItem onclick={() => detach(a.tab.id)}>{m.sidebar_keep_running()}</DropdownMenuItem>
{/if}
<DropdownMenuItem onclick={() => void requestClose([a.tab.id])}>{m.common_action_close()}</DropdownMenuItem>
