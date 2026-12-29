<script lang="ts">
	/**
	 * Names every worktree about to be deleted, with its branch and what deleting it would destroy. Ones with work
	 * stay unless Force is ticked; ones somebody else locked are never deleted.
	 */
	import { Button, Checkbox, Dialog, Spinner } from "@codeatlasdev/ui";
	import { lossesOf, lossLine } from "#lib/shell/loses.ts";
	import { api, type WorktreeRisk } from "#lib/api.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { sidebar } from "./state.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	/** `unknown`: git could not answer, so it is treated as work. */
	type Found = { kept: WorktreeRisk["kept"] | "unknown"; owner?: string };

	let found = $state<Record<string, Found>>({});

	$effect(() => {
		const ids = sidebar.deleteIds;
		let stale = false;
		found = {};
		for (const id of ids)
			api.worktreeRisk(id).then(
				(r) => !stale && (found[id] = r),
				() => !stale && (found[id] = { kept: "unknown" }),
			);
		return () => (stale = true);
	});

	/** What each worktree's terminals would lose, once asked. */
	let running = $state<Record<string, string[]>>({});

	$effect(() => {
		const ids = sidebar.deleteIds;
		let stale = false;
		running = {};
		for (const id of ids)
			void lossesOf(ws.tabsOf(id)).then((l) => !stale && (running[id] = l.map(lossLine)));
		return () => (stale = true);
	});

	const rows = $derived(
		sidebar.deleteIds.map((id) => {
			const p = store.projects.find((x) => x.id === id);
			return { id, name: ws.worktree(id)?.name ?? p?.root.split("/").pop() ?? id, branch: p?.branch };
		}),
	);
	const hasWork = (f: Found | undefined) => !!f?.kept && f.kept !== "locked";
	const checking = $derived(rows.some((r) => !found[r.id] || !running[r.id]));
	const doomed = $derived(
		rows.filter((r) => found[r.id] && (!found[r.id].kept || (sidebar.deleteForce && hasWork(found[r.id])))),
	);

	function why(f: Found): string {
		if (f.kept === "dirty") return m.settings_general_workspace_state_dirty();
		if (f.kept === "unpushed") return m.sidebar_delete_dialog_unpushed();
		if (f.kept === "secrets") return m.sidebar_delete_dialog_secrets();
		if (f.kept === "unknown") return m.sidebar_delete_dialog_unknown();
		return f.owner
			? m.sidebar_delete_dialog_locked({ owner: f.owner })
			: m.sidebar_delete_dialog_locked_someone();
	}

	async function deleteChosen() {
		// Taken now: closing the dialog clears what was checked. Force goes only where there is work to discard.
		const todo = doomed.map((r) => ({ id: r.id, force: sidebar.deleteForce && hasWork(found[r.id]) }));
		sidebar.deleteIds = [];
		sidebar.multi = {};
		for (const t of todo) worktrees.removing[t.id] = true;
		for (const t of todo) await worktrees.remove(t.id, t.force);
	}
</script>

<Dialog
	open={sidebar.deleteIds.length > 0}
	onOpenChange={(o) => !o && (sidebar.deleteIds = [])}
	title={m.sidebar_delete_dialog_title({ count: sidebar.deleteIds.length })}
	description={m.sidebar_delete_dialog_body()}
	size="sm"
>
	<ul>
		{#each rows as r (r.id)}
			{@const f = found[r.id]}
			<li>
				<span class="name">{r.name}</span>
				{#if r.branch}<span class="branch">{r.branch}</span>{/if}
				{#if !f}<span data-checking><Spinner size={11} /></span>{:else if f.kept}
					<span class="why">{why(f)}</span>
				{/if}
				{#each running[r.id] ?? [] as line (line)}
					<span class="why ends">{line}</span>
				{/each}
			</li>
		{/each}
	</ul>
	{#if rows.some((r) => hasWork(found[r.id]))}
		<p>{m.sidebar_delete_dialog_left_out()}</p>
		<Checkbox bind:checked={sidebar.deleteForce} label={m.sidebar_delete_dialog_force()} />
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (sidebar.deleteIds = [])}>{m.common_action_cancel()}</Button>
		<Button variant="destructive" disabled={checking || !doomed.length} onclick={deleteChosen}>
			{m.common_action_delete()}
		</Button>
	{/snippet}
</Dialog>

<style>
	ul {
		margin: 0 0 12px;
		padding: 0;
		list-style: none;
		max-height: 40vh;
		overflow: auto;
		font-size: 12px;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 8px;
		align-items: center;
		padding: 3px 0;
		overflow-wrap: anywhere;
	}
	.name {
		font-weight: 600;
	}
	.branch {
		font-family: ui-monospace, monospace;
		color: var(--ca-text-secondary);
	}
	.ends {
		flex-basis: 100%;
	}
	.why {
		color: var(--ca-semantic-error);
	}
	p {
		margin: 0 0 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
