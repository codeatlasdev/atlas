<script lang="ts">
	import TabMail from "#lib/mail/TabMail.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { computers } from "#lib/computers/computers.svelte.ts";
	/**
	 * The line above an agent: project, worktree and branch it works in. When it went to another worktree, the line says
	 * so and takes its tab there on request (#1439).
	 */
	import { Button } from "@codeatlasdev/ui";
	import { ArrowRight, GitBranch } from "@lucide/svelte";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { MessageCircle } from "@lucide/svelte";

	let { tab }: { tab: Tab } = $props();

	const place = $derived(agents.place(tab));
	const silent = $derived(agents.silent(tab));
	const w = $derived(ws.worktree(place.worktreeId));
	const project = $derived(store.projects.find((p) => p.id === w?.repoId)?.name);
	const from = $derived(ws.worktree(tab.worktreeId));
	// hostd reads it where the agent works, so a `git switch` there shows without waiting for the sidebar.
	const branch = $derived(agents.status[tab.id]?.work_branch || w?.branch);
	const name = (x: { isMain: boolean; name: string } | undefined) =>
		!x ? "" : x.isMain ? m.workbench_agent_where_main() : x.name;

	const switchable = $derived(
		agents.list.some((a) => a.id === tab.agent && a.chat) &&
			!tab.watch &&
			!ws.worktree(tab.worktreeId)?.hostId,
	);
	const working = $derived(agents.status[tab.id]?.state === "working");
	/** A move to the chat that waits for the person's choice, or for the turn to end. */
	let leaving = $state<"ask" | "wait">();

	const move = () => void import("#lib/projectChat/chats.svelte.ts").then((c) => c.toChat(tab));
	function leave() {
		if (!switchable) return;
		if (working) leaving = "ask";
		else move();
	}

	$effect(() => {
		if (leaving !== "wait" || working) return;
		leaving = undefined;
		move();
	});

	$effect(() => {
		addEventListener("atlas:chat-terminal", onswitch);
		return () => removeEventListener("atlas:chat-terminal", onswitch);
	});

	function onswitch(e: Event) {
		if ((e as CustomEvent<string>).detail === tab.id) leave();
	}

	function follow(worktreeId: string) {
		// The sidebar's highlight is its own selection.
		store.selected = worktreeId;
		ws.moveTabToWorktree(tab.id, worktreeId);
	}
</script>

<div class="where" class:moved={place.moved} role="note" aria-label={m.workbench_agent_where_label()}>
	{#if silent && w}
		<span class="note">
			{m.workbench_agent_where_unknown({ project: project ?? "", name: name(w), agent: silent.label })}
		</span>
		{#if silent.enable}
			<Button size="sm" variant="ghost" onclick={() => agents.enableIntegration(silent.enable!)}>
				{m.shell_space_view_integration_enable()}
			</Button>
		{/if}
	{:else if w}
		<span class="place" title={w.path}>
			{#if computers.elsewhere(w.computer)}<Lazy
					load={() => import("#lib/computers/ComputerTag.svelte")}
					props={{ id: w.computer }}
				/>{/if}
			<span class="dim">{project}</span>
			<span class="dim" aria-hidden="true">›</span>
			<span>{name(w)}</span>
			{#if branch}
				<span class="branch"><GitBranch size={11} />{branch}</span>
			{/if}
		</span>
		{#if place.moved}
			<span class="dim note">{m.workbench_agent_where_moved({ name: name(from) })}</span>
			<Button size="sm" variant="ghost" onclick={() => follow(w.id)}>
				{#snippet leading()}<ArrowRight size={12} />{/snippet}
				{m.workbench_agent_where_follow()}
			</Button>
		{/if}
	{:else}
		<span class="place" title={place.folder}>
			{m.workbench_agent_where_unlisted({ folder: place.folder ?? "" })}
		</span>
	{/if}
	{#if switchable}
		<span class="switch">
			{#if leaving}
				<span class="note">
					{leaving === "wait" ? m.project_chat_waiting_turn() : m.project_chat_working_choice()}
				</span>
				{#if leaving === "ask"}
					<Button size="sm" variant="ghost" onclick={() => (leaving = "wait")}
						>{m.project_chat_after_turn()}</Button
					>
					<Button
						size="sm"
						variant="ghost"
						onclick={() => {
							leaving = undefined;
							move();
						}}>{m.project_chat_stop_now()}</Button
					>
				{/if}
				<Button size="sm" variant="ghost" onclick={() => (leaving = undefined)}
					>{m.common_action_cancel()}</Button
				>
			{:else}
				<Button size="sm" variant="ghost" onclick={leave}>
					{#snippet leading()}<MessageCircle size={12} />{/snippet}
					{m.project_chat_open_chat()}
				</Button>
			{/if}
		</span>
	{/if}
</div>
{#if tab.kind === "terminal"}
	<TabMail {tab} />
{/if}

<style>
	.where {
		display: flex;
		align-items: center;
		gap: 10px;
		height: 24px;
		flex-shrink: 0;
		padding: 0 10px;
		font-size: 11.5px;
		color: var(--ca-text-primary);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		white-space: nowrap;
		min-width: 0;
	}
	.switch {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		margin-left: auto;
	}
	.moved {
		background: color-mix(in oklab, var(--ca-brand-main) 10%, transparent);
	}
	.place,
	.branch {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.branch {
		margin-left: 4px;
		font-family: var(--ca-font-mono, monospace);
	}
	.dim {
		color: var(--ca-text-secondary);
	}
	.note {
		overflow: hidden;
		text-overflow: ellipsis;
	}
</style>
