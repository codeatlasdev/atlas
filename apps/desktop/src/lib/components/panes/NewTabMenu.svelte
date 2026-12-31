<script lang="ts">
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	/** The "+" menu of a tab strip: what a new tab can be. What is done to a tab is in the tab's own menu (right click). */
	import { DropdownMenu, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import {
		FileCode2,
		FileDiff,
		GitPullRequest,
		LayoutGrid,
		Plus,
		ScrollText,
		SquareTerminal,
	} from "@lucide/svelte";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { openDiff } from "#lib/stores/files.svelte.ts";
	import { pr } from "#lib/stores/pr.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";

	let {
		groupId,
		worktreeId,
	}: {
		groupId: string;
		/** The copy of the project a new tab runs in, unless another one is chosen: that of the tab in front. */
		worktreeId: string | undefined;
	} = $props();

	const w = $derived(ws.worktree(worktreeId));
	const project = $derived(store.projects.find((p) => p.id === w?.repoId));
	/** One agent, the default: another one is chosen in Settings, or inside the chat. */
	const agent = $derived(agents.first());
	/** With several computers, where `Run on` (loaded with the menu) says work of this folder starts. */
	let there = $state<{ project?: string; target?: string | undefined }>({});
	const target = $derived(computers.several ? (there.project === w?.id ? there.target : undefined) : w?.id);

	function start(agent: string) {
		if (!target) return;
		if (w && ws.home(target) === ws.home(w.id))
			return void agents.launch(target, agent, { groupId, chat: false });
		store.selected = target;
		ws.select(target);
		void agents.launch(target, agent, { chat: false });
	}
	async function terminal() {
		if (!w) return;
		const { startIn } = await import("#lib/computers/startIn.ts");
		const there = await startIn(w.id);
		if (there) await ws.newTerminal(there, ws.home(there) === ws.home(w.id) ? { groupId } : {});
	}
	const newTabKey = $derived(shortcutFor("workspace::NewTerminal"));

	function openKind(kind: "services" | "logs" | "config") {
		if (!w) return;
		// Stored as these English names and drawn in the app's language by `tabLabel`.
		const labels = { services: "Panel", logs: "Logs", config: "Config" };
		ws.reveal(w.id, (t) => t.kind === kind, { kind, label: labels[kind] });
	}
</script>

<DropdownMenu align="start" class="newtab-menu">
	{#snippet triggerChild(props)}
		<button
			type="button"
			{...props}
			class="plus"
			data-tour="new-tab"
			aria-label={m.workbench_new_tab_menu_new_tab()}
			title={newTabKey
				? m.workbench_new_tab_menu_new_tab_key({ key: newTabKey })
				: m.workbench_new_tab_menu_new_tab()}
		>
			<Plus size={14} />
		</button>
	{/snippet}
	<DropdownMenuItem onclick={() => void terminal()}>
		{#snippet icon()}<SquareTerminal />{/snippet}
		{m.crew_chat_header_terminal()}
		<span class="kbd">{shortcutFor("workspace::NewTerminal") ?? ""}</span>
	</DropdownMenuItem>
	{#if w && computers.several}
		<Lazy load={() => import("#lib/computers/RunOnSub.svelte")} props={{ projectId: w.id, there }} />
	{/if}
	{#if w && !w.hostId}
		<Lazy
			load={() => import("./ChatMenu.svelte")}
			props={{ worktreeId: w.id, groupId, target, problem: !target }}
		/>
	{/if}
	{#if agent}
		<DropdownMenuItem brandIcon disabled={!target} onclick={() => start(agent.id)}>
			{#snippet icon()}<AgentLogo agent={agent.id} bare />{/snippet}
			{m.workbench_new_tab_menu_agent_terminal({ label: agent.label })}
		</DropdownMenuItem>
	{/if}
	{#if w && project?.kind !== "folder"}<DropdownMenuSeparator />{/if}
	{#if project && project.kind !== "folder"}
		<DropdownMenuItem onclick={() => openKind("services")}>
			{#snippet icon()}<LayoutGrid />{/snippet}
			{m.workbench_tab_panel()}
		</DropdownMenuItem>
		<DropdownMenuItem onclick={() => openKind("logs")}>
			{#snippet icon()}<ScrollText />{/snippet}
			{m.shell_commands_logs()}
		</DropdownMenuItem>
		<DropdownMenuItem onclick={() => openKind("config")}>
			{#snippet icon()}<FileCode2 />{/snippet}
			{m.shell_commands_config()}
		</DropdownMenuItem>
	{/if}
	{#if w && project?.kind !== "folder"}
		<DropdownMenuItem onclick={() => openDiff(w.id)}>
			{#snippet icon()}<FileDiff />{/snippet}
			{m.workbench_tab_diff()}
		</DropdownMenuItem>
		<DropdownMenuItem onclick={() => pr.openTab(w.id)}>
			{#snippet icon()}<GitPullRequest />{/snippet}
			{m.workbench_tab_pull_request()}
		</DropdownMenuItem>
	{/if}
</DropdownMenu>

<style>
	/* As tall as the window leaves room for (the kit caps it by `--ca-available-height`); when it still scrolls, the
	   scrollbar stays on screen instead of macOS's hidden overlay one. */
	:global(.ca-dropdown-content.newtab-menu) {
		--ca-menu-max: 100vh;
		scrollbar-width: auto;
	}
	:global(.newtab-menu::-webkit-scrollbar) {
		width: 8px;
	}
	:global(.newtab-menu::-webkit-scrollbar-thumb) {
		border-radius: 4px;
		background: var(--ca-outline-default);
	}
	.plus {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 24px;
		height: 24px;
		border: 0;
		border-radius: 4px;
		background: none;
		/* the kit's trigger sets a dark-theme glass white here: inheriting it left the + at 1.03:1 on light themes */
		color: var(--ca-text-secondary);
		transition:
			opacity 120ms ease-out,
			background 120ms ease-out;
	}
	.plus:hover {
		opacity: 1;
		background: var(--ca-action-hover);
	}
	.kbd {
		margin-left: auto;
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
</style>
