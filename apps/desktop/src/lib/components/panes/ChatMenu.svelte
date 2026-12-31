<!-- The chats of the "+" menu: a new one, whose agent is changed inside it, and the last sessions of the project. -->
<script lang="ts">
	import { DropdownMenuItem, DropdownMenuSub, DropdownMenuSubTrigger } from "@codeatlasdev/ui";
	import { History, MessageCircle } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { setOpenAs } from "#lib/projectChat/chats.svelte.ts";
	import {
		foldersOf,
		goSession,
		keyOf,
		listSessions,
		usable,
		type Session,
	} from "#lib/projectChat/sessions.ts";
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
		/** Where a new chat starts, when it is not this copy (`Run on`). */
		target?: string | undefined;
		problem?: boolean;
	} = $props();

	let past = $state.raw<Session[]>([]);
	$effect(() => {
		const cwds = foldersOf(worktreeId, "project");
		if (cwds.length)
			void listSessions({ cwds, limit: 10 }).then(
				(r) => (past = r.sessions.filter(usable).slice(0, 5)),
				() => {},
			);
	});

	const agent = $derived(agents.first(true)?.id);

	function start(agent: string) {
		const at = target ?? worktreeId;
		void setOpenAs(agent, "chat");
		const here = ws.home(at) === ws.home(worktreeId);
		if (!here) ws.select(at);
		void agents.launch(at, agent, { groupId: here ? groupId : undefined, chat: true });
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
		{#each past as s (keyOf(s))}
			<DropdownMenuItem brandIcon onclick={() => void goSession(s, { worktreeId, groupId })}>
				{#snippet icon()}<AgentLogo agent={s.agent} bare />{/snippet}
				<span class="title">{s.title ?? s.agent}</span>
			</DropdownMenuItem>
		{/each}
	</DropdownMenuSub>
{/if}

<style>
	.title {
		max-width: 260px;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.kbd {
		margin-left: auto;
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
</style>
