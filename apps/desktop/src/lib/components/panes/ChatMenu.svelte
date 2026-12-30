<!-- The chats of the "+" menu: a new one of each agent that has a chat, then the last ones of this folder. -->
<script lang="ts">
	import { DropdownMenuItem } from "@codeatlasdev/ui";
	import { MessageCircle } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { ago } from "#lib/components/sidebar/discovery.ts";
	import { m } from "#lib/i18n/m.ts";
	import { listChats, setOpenAs, showChat, type ChatSummary } from "#lib/projectChat/chats.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let {
		worktreeId,
		groupId,
		target,
		problem = false,
	}: {
		worktreeId: string;
		groupId: string;
		/** Where a new chat starts, when it is not this folder (`Run on`). */
		target?: string | undefined;
		problem?: boolean;
	} = $props();

	let past = $state<ChatSummary[]>([]);
	$effect(() => {
		const path = ws.worktree(worktreeId)?.path;
		if (path)
			void listChats(path).then(
				(all) => (past = all.slice(0, 5)),
				() => {},
			);
	});

	function start(agent: string) {
		const at = target ?? worktreeId;
		void setOpenAs(agent, "chat");
		if (at !== worktreeId) ws.select(at);
		void agents.launch(at, agent, { groupId: at === worktreeId ? groupId : undefined, chat: true });
	}
</script>

{#each agents.list.filter((a) => a.installed && a.chat) as a (a.id)}
	<DropdownMenuItem disabled={problem} onclick={() => start(a.id)}>
		{#snippet icon()}<MessageCircle />{/snippet}
		{m.project_chat_new_of({ agent: a.label })}
	</DropdownMenuItem>
{/each}
{#each past as c (c.conversation)}
	{#if c.unreadable}
		<DropdownMenuItem disabled>
			{c.unreadable === "chat.record_newer" ? m.chat_wire_record_newer() : m.chat_wire_record_unreadable()}
		</DropdownMenuItem>
	{:else}
		<DropdownMenuItem brandIcon onclick={() => showChat(worktreeId, c.agent, c.conversation, groupId)}>
			{#snippet icon()}<AgentLogo agent={c.agent} bare />{/snippet}
			{m.project_chat_past({ time: ago(c.updated_ms / 1000) })}
		</DropdownMenuItem>
	{/if}
{/each}
