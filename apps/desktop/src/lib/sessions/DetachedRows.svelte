<script lang="ts">
	/** Terminals of the project whose tab was closed with "keep running". */
	import { DropdownMenuItem } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { showTab } from "#lib/stores/openAgents.ts";
	import { tabName } from "#lib/stores/tabName.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { endDetached, reattach } from "#lib/stores/closedTabs.svelte.ts";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { askEndTerminal } from "./end.ts";
	import KeptRow from "./KeptRow.svelte";

	let { repoId }: { repoId: string } = $props();

	const kept = $derived(ws.doc.detached.filter((t) => ws.worktree(t.worktreeId)?.repoId === repoId));

	/** One that is over has nothing to lose: its row just leaves. */
	async function end(tab: Tab, name: string, over: boolean) {
		if (over || (await askEndTerminal(tab, name))) endDetached(tab.id);
	}

	function open(id: string) {
		const tab = reattach(id);
		if (tab) showTab(tab);
	}
</script>

{#each kept as t (t.id)}
	{@const name = tabName(t)}
	{@const over = ws.ended(t)}
	<KeptRow
		{name}
		agent={t.agent}
		note={over ? m.sidebar_kept_ended() : m.sidebar_kept_running()}
		status={over ? null : (agents.status[t.id]?.state ?? null)}
		onopen={() => open(t.id)}
	>
		{#snippet menu()}
			<DropdownMenuItem onclick={() => open(t.id)}>{m.common_action_open()}</DropdownMenuItem>
			<DropdownMenuItem onclick={() => void end(t, name, !!over)}>
				{over ? m.sidebar_forget() : m.sidebar_end()}
			</DropdownMenuItem>
		{/snippet}
	</KeptRow>
{/each}
