<script lang="ts">
	/** Every agent that is open, by what it needs, as a list or as a board; under the list, the sessions that are over. */
	import { useNow } from "#lib/clock.svelte.ts";
	import { EmptyState, Card, SegmentedControl, Select } from "@codeatlasdev/ui";
	import Art from "#lib/art/Art.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import { runCommand, shortcutFor } from "#lib/keymap.svelte.ts";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import type { AgentState } from "#lib/stores/agents.svelte.ts";
	import { openAgents, pastSessions, plain, showAgent } from "#lib/stores/openAgents.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import SideSection from "#lib/shell/side/SideSection.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { agentStateLabel } from "#lib/agentState.ts";

	let { mode }: { mode: "agents" | "dashboard" } = $props();
	/** `all` = no filter (the kit Select has no empty value). */
	let repo = $state("all");
	let stateFilter = $state<AgentState | "all">("all");

	const columns = $derived<{ title: string; states: AgentState[] }[]>([
		{ title: m.crew_chat_header_needs_you(), states: ["blocked", "waiting"] },
		{ title: m.crew_chat_header_working(), states: ["working"] },
		{ title: m.workbench_agents_column_done(), states: ["done"] },
		{ title: m.workbench_agents_column_idle(), states: ["idle"] },
	]);

	const all = $derived(openAgents());
	const kept = (repoId: string | undefined, state: string) =>
		(repo === "all" || repoId === repo) && (stateFilter === "all" || state === stateFilter);
	const shown = $derived(all.filter((a) => kept(a.repoId, a.state)));
	const working = $derived(all.filter((a) => a.state === "working").length);
	const past = $derived(
		pastSessions(ws.doc.feed, all).filter((e) => kept(ws.worktree(e.worktreeId)?.repoId, e.state)),
	);
	/** Closed while agents are open: what is over is not what the person came for. */
	let history = $state<boolean>();
	const historyOpen = $derived(history ?? !shown.length);
	const repos = $derived(store.projects.filter((p) => !p.parent));

	/** The tab of a session that is over is closed: the worktree it was about still opens. */
	function openPlace(e: { tabId: string; worktreeId: string }) {
		const t = ws.tab(e.tabId);
		if (t) return showAgent(t);
		if (!ws.worktree(e.worktreeId)) return;
		ws.view = "worktree";
		store.selected = e.worktreeId;
		ws.select(e.worktreeId);
	}

	const clock = useNow(15_000);
	const age = (ts: number) => {
		const s = Math.max(0, Math.floor((clock.now - ts) / 1000));
		return s < 60 ? `${s}s` : s < 3600 ? `${Math.floor(s / 60)}m` : `${Math.floor(s / 3600)}h`;
	};
	/** Project, worktree and branch; `branch` is where the agent was last seen, when it says more than the list. */
	const where = (worktreeId: string, branch?: string | null, unknown = false) => {
		const w = ws.worktree(worktreeId);
		if (!w) return "?";
		const project = store.projects.find((p) => p.id === w.repoId)?.name ?? "";
		const on = branch || w.branch;
		const at = `${project} / ${w.isMain ? m.workbench_agent_where_main() : w.name}${on ? ` · ${on}` : ""}`;
		return unknown ? m.workbench_agent_where_unsure({ place: at }) : at;
	};
</script>

<header data-tauri-drag-region>
	<ShowSidebar />
	<h1>{m.workbench_agents_title_agents()}</h1>
	{#if all.length}
		<span class="sub">{m.workbench_agents_summary({ working, total: all.length })}</span>
	{/if}
	{#if all.length || past.length || mail.list.length || mail.page === "messages" || repo !== "all" || stateFilter !== "all"}
		<div class="filters">
			<SegmentedControl
				size="sm"
				aria-label={m.workbench_agents_layout()}
				value={mail.page === "messages" ? "messages" : mode}
				items={[
					{ value: "agents", label: m.workbench_agents_layout_list() },
					{ value: "dashboard", label: m.workbench_agents_layout_board() },
					{ value: "messages", label: m.mail_show_messages() },
				]}
				onchange={(v) => {
					mail.page = v === "messages" ? "messages" : "activity";
					if (v !== "messages") ws.view = v as "agents" | "dashboard";
				}}
			/>
			{#if mail.page !== "messages"}
				<Select
					size="sm"
					value={repo}
					options={[
						{ value: "all", label: m.workbench_agents_all_projects() },
						...repos.map((r) => ({ value: r.id, label: r.name })),
					]}
					onchange={(v) => (repo = v)}
				/>
				<Select
					size="sm"
					value={stateFilter}
					options={[
						{ value: "all", label: m.workbench_agents_all_states() },
						...(["working", "waiting", "blocked", "done", "idle"] as const).map((s) => ({
							value: s,
							label: agentStateLabel(s),
						})),
					]}
					onchange={(v) => (stateFilter = v as AgentState | "all")}
				/>
			{/if}
		</div>
	{/if}
</header>

{#snippet none(title: string, filtered = false)}
	<div class="none">
		<EmptyState
			{title}
			description={filtered
				? m.workbench_agents_empty_filtered()
				: !store.projects.length
					? m.workbench_agents_empty_no_project()
					: !ws.selected
						? m.workbench_agents_empty_no_worktree()
						: m.workbench_agents_empty_no_activity_here()}
		>
			{#snippet art()}
				<Art scene={filtered ? "filtered" : !store.projects.length ? "no-project" : "no-agents"} size="lg" />
			{/snippet}
			{#snippet actions()}
				{#if filtered}
					<button class="start" onclick={() => ((repo = "all"), (stateFilter = "all"))}>
						{m.workbench_agents_clear_filters()}
					</button>
				{:else if !store.projects.length}
					<button class="start" onclick={() => runCommand("atlas::AddProject")}>
						{m.workbench_agents_add_project()}
					</button>
				{:else if !ws.selected}
					<button class="start" onclick={() => (ws.view = "worktree")}>
						{m.workbench_agents_choose_worktree()}
					</button>
				{:else}
					<button class="start" onclick={() => runCommand("atlas::NewAgentSession")}>
						{m.workbench_agents_new_session()} <kbd>{shortcutFor("atlas::NewAgentSession") ?? ""}</kbd>
					</button>
				{/if}
			{/snippet}
		</EmptyState>
	</div>
{/snippet}

{#if mail.page === "messages"}
	<Lazy load={() => import("#lib/mail/AgentsTalk.svelte")} props={{}} />
{:else if !all.length && !past.length}
	{@const filtered = repo !== "all" || stateFilter !== "all"}
	{@render none(filtered ? m.workbench_agents_feed_no_match() : m.workbench_agents_none_title(), filtered)}
{:else if mode === "dashboard"}
	<div class="board">
		{#each columns as col (col.title)}
			{@const items = shown.filter((a) => col.states.includes(a.state))}
			<section>
				<h2>{col.title} <span>{items.length}</span></h2>
				{#each items as a (a.tab.id)}
					<button class="card" onclick={() => showAgent(a.tab)}>
						<Card padding="sm">
							<div class="row">
								<AgentGlyph state={a.state} /><AgentLogo agent={a.agent} size={13} /><b>{a.name}</b>
							</div>
							<!-- Its own line: beside the name it was cut to "shop / …", which says nothing about where. -->
							<div class="dim place">{where(a.at, a.branch, a.unsure)}</div>
							{#if a.said}<p class="msg">{a.said}</p>{/if}
							<div class="dim">{m.workbench_agents_in_state({ age: age(a.since) })}</div>
						</Card>
					</button>
				{/each}
			</section>
		{/each}
	</div>
{:else}
	<div class="list">
		{#each columns as col (col.title)}
			{@const items = shown.filter((a) => col.states.includes(a.state))}
			{#if items.length}
				<section>
					<h2>{col.title} <span>{items.length}</span></h2>
					{#each items as a (a.tab.id)}
						<button class="line" onclick={() => showAgent(a.tab)}>
							<AgentGlyph state={a.state} />
							<AgentLogo agent={a.agent} size={16} />
							<span class="who"><b>{a.name}</b><small>{where(a.at, a.branch, a.unsure)}</small></span>
							<span class="said">{a.said}</span>
							<span class="time">{age(a.since)}</span>
						</button>
					{/each}
				</section>
			{/if}
		{/each}
		{#if past.length}
			<SideSection
				label={m.workbench_agents_history()}
				count={past.length}
				open={historyOpen}
				ontoggle={() => (history = !historyOpen)}
			/>
			{#if historyOpen}
				<!-- Keyed by the entry itself: new ones are prepended, and a row that stays keeps its hover, focus and selection. -->
				{#each past as e (e)}
					<!-- Its worktree may be gone too: then there is nowhere to go. -->
					<button
						class="line past"
						disabled={!ws.tab(e.tabId) && !ws.worktree(e.worktreeId)}
						onclick={() => openPlace(e)}
					>
						<!-- It is over: a spinner would say it still works. -->
						<AgentGlyph state={e.state === "done" ? "done" : "idle"} />
						<AgentLogo agent={e.agent} size={13} />
						<span class="who">{where(e.worktreeId)}</span>
						<span class="said">{plain(e.text ?? "")}</span>
						<span class="time">{dateTime(e.ts, { dateStyle: "short", timeStyle: "short" })}</span>
					</button>
				{/each}
			{/if}
		{/if}
	</div>
{/if}

<style>
	header {
		display: flex;
		/* A narrow window has the filters on a line of their own. */
		flex-wrap: wrap;
		align-items: center;
		gap: 10px;
		padding: 16px 20px 12px;
	}
	/* The caption band only widens the row's own padding (see ProjectHeader.svelte, #739). */
	:global(html.custom-chrome) header {
		padding-right: max(20px, var(--caption-controls));
	}
	h1 {
		margin: 0;
		font-size: 22px;
		font-weight: 700;
		letter-spacing: -0.02em;
	}
	.sub {
		font-size: 12px;
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
	}
	.filters {
		margin-left: auto;
		display: flex;
		flex-shrink: 0;
		gap: 8px;
		/* "All projects" wrapped onto two lines inside its own box. */
		white-space: nowrap;
	}
	/* The kit's switch scrolls inside itself when it has less room than its words: here it showed one of the two. */
	.filters > :global(.ca-seg) {
		min-width: max-content;
	}
	.none {
		flex: 1;
		display: grid;
		place-items: center;
	}
	.start {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		height: 30px;
		padding: 0 12px;
		border: 0;
		border-radius: 8px;
		font: inherit;
		font-weight: 600;
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
		transition: background 120ms ease-out;
	}
	.start:hover {
		background: var(--ca-brand-fill-hover);
	}
	.start kbd {
		font: inherit;
		font-size: 11px;
		color: inherit;
	}
	/* Both classes: `.dim` below clips to one line, and a card's location must wrap. */
	.dim.place {
		margin-top: 2px;
		white-space: normal;
		overflow-wrap: anywhere;
	}
	.board {
		font-variant-numeric: tabular-nums;
		flex: 1;
		display: grid;
		grid-template-columns: repeat(4, minmax(0, 1fr));
		gap: 12px;
		padding: 0 16px 16px;
		overflow: auto;
	}
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-width: 0;
	}
	h2 {
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
		margin: 0 0 4px;
	}
	h2 span {
		color: var(--ca-text-secondary);
	}
	.card {
		border: 0;
		padding: 0;
		background: none;
		text-align: left;
		font: inherit;
		color: inherit;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 12.5px;
		min-width: 0;
	}
	.row b {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.msg {
		margin: 6px 0 0;
		font-size: 12px;
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
		overflow: hidden;
		color: var(--ca-text-secondary);
	}
	.dim {
		font-size: 11px;
		color: var(--ca-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.list {
		flex: 1;
		overflow: auto;
		padding: 0 14px 16px;
		font-variant-numeric: tabular-nums;
	}
	.list section {
		gap: 0;
		margin-bottom: 14px;
	}
	.list h2 {
		padding: 0 8px;
	}
	.line {
		display: grid;
		grid-template-columns: 14px 16px minmax(0, 2fr) minmax(0, 3fr) 3.5em;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-height: 44px;
		padding: 4px 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 13px;
		color: inherit;
		text-align: left;
		transition: background 120ms ease-out;
	}
	.line:hover:not(:disabled) {
		background: var(--ca-action-hover);
	}
	.line.past {
		grid-template-columns: 14px 16px minmax(0, 2fr) minmax(0, 3fr) 9em;
		min-height: 30px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.who {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.who,
	.who > *,
	.said {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.who b {
		font-weight: 600;
	}
	.who small,
	.said,
	.time {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.said {
		font-size: 12px;
	}
	.time {
		text-align: end;
	}
	.card {
		transition: transform 120ms ease-out;
	}
	.card:active {
		transform: scale(0.99);
	}
</style>
