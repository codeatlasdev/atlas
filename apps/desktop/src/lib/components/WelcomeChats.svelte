<!-- The empty worktree's way into a chat: a new one, and the last ones of this folder. -->
<script lang="ts">
	import Lazy from "#lib/components/Lazy.svelte";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { useRunOn } from "#lib/computers/useRunOn.svelte.ts";
	import { Kbd } from "@codeatlasdev/ui";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { ago } from "#lib/components/sidebar/discovery.ts";
	import { m } from "#lib/i18n/m.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { listChats, showChat, type ChatSummary } from "#lib/projectChat/chats.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { worktreeId }: { worktreeId: string } = $props();

	const folder = $derived(ws.worktree(worktreeId));
	/** Where a new chat starts: this folder, or the project's copy on the computer chosen. */
	const run = useRunOn(() => worktreeId);
	async function start(agent: string) {
		const target = run.target;
		if (!target) return;
		if (target !== worktreeId) {
			store.selected = target;
			ws.select(target);
		}
		await agents.launch(target, agent, { chat: true });
	}
	const local = $derived(folder && !folder.hostId ? folder.path : undefined);
	/** The agent a new chat would be of. */
	const agent = $derived(
		local
			? (agents.list.find((a) => a.id === agents.defaultAgent && a.installed && a.chat) ??
					agents.list.find((a) => a.installed && a.chat))
			: undefined,
	);
	let past = $state<ChatSummary[]>([]);
	$effect(() => {
		past = [];
		if (local)
			void listChats(local).then(
				(all) => (past = all.slice(0, 5)),
				() => {},
			);
	});
</script>

{#if agent}
	<div class="chats">
		{#if computers.several}
			<!-- Its height is kept while the control loads: the buttons under it never move. -->
			<div class="run">
				{#if run.r}
					<Lazy
						load={() => import("#lib/computers/RunOn.svelte")}
						props={{ r: run.r, projectId: worktreeId }}
					/>
				{/if}
			</div>
		{/if}
		<button class="action" disabled={!run.target} onclick={() => void start(agent.id)}>
			<AgentLogo agent={agent.id} size={16} />
			<b>{m.project_chat_new_of({ agent: agent.label })}</b>
			{#if shortcutFor("atlas::NewAgentChat")}<Kbd>{shortcutFor("atlas::NewAgentChat")}</Kbd>{/if}
		</button>
		{#each past as c (c.conversation)}
			{#if c.unreadable}
				<p>
					{c.unreadable === "chat.record_newer"
						? m.chat_wire_record_newer()
						: m.chat_wire_record_unreadable()}
				</p>
			{:else}
				<button class="action" onclick={() => showChat(worktreeId, c.agent, c.conversation)}>
					<AgentLogo agent={c.agent} size={16} />
					<b>{m.project_chat_past({ time: ago(c.updated_ms / 1000) })}</b>
				</button>
			{/if}
		{/each}
	</div>
{/if}

<style>
	.chats {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin-top: 8px;
	}
	.run {
		min-height: 26px;
	}
	.action {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 9px;
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		font: inherit;
		text-align: left;
	}
	.action:disabled {
		opacity: 0.55;
	}
	.action:not(:disabled):hover {
		background: var(--ca-action-hover);
	}
	b {
		flex: 1;
		min-width: 0;
		font-size: 13px;
		font-weight: 600;
	}
	p {
		margin: 0;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
