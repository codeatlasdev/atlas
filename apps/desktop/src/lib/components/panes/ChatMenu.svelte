<!-- The chats of the "+" menu: a new one, whose agent is changed inside it, and the last ones of this folder. -->
<script lang="ts">
	import { DropdownMenuItem, DropdownMenuSub, DropdownMenuSubTrigger } from "@codeatlasdev/ui";
	import { History, MessageCircle } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { ago } from "#lib/components/sidebar/discovery.ts";
	import { m } from "#lib/i18n/m.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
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

	const agent = $derived(agents.first(true)?.id);

	function start(agent: string) {
		const at = target ?? worktreeId;
		void setOpenAs(agent, "chat");
		if (at !== worktreeId) ws.select(at);
		void agents.launch(at, agent, { groupId: at === worktreeId ? groupId : undefined, chat: true });
	}
</script>

{#if agent}
	<DropdownMenuItem disabled={problem} onclick={() => start(agent)}>
		{#snippet icon()}<MessageCircle />{/snippet}
		{m.project_chat_new()}
		<span class="kbd">{shortcutFor("atlas::NewAgentChat") ?? ""}</span>
	</DropdownMenuItem>
{/if}
{#if past.length}
	<DropdownMenuSub>
		{#snippet trigger()}
			<DropdownMenuSubTrigger>
				{#snippet icon()}<History />{/snippet}
				{m.project_chat_recent()}
			</DropdownMenuSubTrigger>
		{/snippet}
		{#each past as c (c.conversation)}
			{#if c.unreadable}
				<DropdownMenuItem disabled>
					{c.unreadable === "chat.record_newer"
						? m.chat_wire_record_newer()
						: m.chat_wire_record_unreadable()}
				</DropdownMenuItem>
			{:else}
				<DropdownMenuItem brandIcon onclick={() => showChat(worktreeId, c.agent, c.conversation, groupId)}>
					{#snippet icon()}<AgentLogo agent={c.agent} bare />{/snippet}
					{m.project_chat_past({ time: ago(c.updated_ms / 1000) })}
				</DropdownMenuItem>
			{/if}
		{/each}
	</DropdownMenuSub>
{/if}

<style>
	.kbd {
		margin-left: auto;
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
</style>
