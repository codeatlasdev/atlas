<script lang="ts">
	import { useNow } from "#lib/clock.svelte.ts";
	import { EmptyState, Card, Select, SegmentedControl } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import Art from "#lib/art/Art.svelte";
	import { runCommand, shortcutFor } from "#lib/keymap.svelte.ts";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { agents, type AgentState } from "#lib/stores/agents.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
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

	let panes = $derived(
		ws.doc.tabs
			.filter((t) => t.agent && t.pty)
			.map((t) => {
				const at = agents.place(t).worktreeId ?? t.worktreeId;
				return { tab: t, st: agents.status[t.id], at, w: ws.worktree(at), unknown: !!agents.silent(t) };
			})
			.filter((x) => x.w),
	);
	let feed = $derived(
		ws.doc.feed.filter(
			(e) =>
				(repo === "all" || ws.worktree(e.worktreeId)?.repoId === repo) &&
				(stateFilter === "all" || e.state === stateFilter),
		),
	);
	let running = $derived(panes.filter((p) => p.st?.state === "working"));
	/** Every open agent the filters keep, listed above the history: an idle one is still there to go back to. */
	let open = $derived(
		panes.filter(
			(p) =>
				(repo === "all" || p.w?.repoId === repo) &&
				(stateFilter === "all" || (p.st?.state ?? "idle") === stateFilter),
		),
	);
	const repos = $derived(store.projects.filter((p) => !p.parent));

	/** Show an agent's tab; once it is closed, the worktree the entry is about still opens. */
	function focus(tabId: string, worktreeId?: string) {
		const t = ws.tab(tabId);
		const id = t?.worktreeId ?? worktreeId;
		if (!id || !ws.worktree(id)) return;
		ws.view = "worktree";
		store.selected = id;
		ws.select(id);
		if (t) ws.activate(t.id);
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
	<h1>{mode === "agents" ? m.workbench_agents_title_agents() : m.workbench_agents_title_dashboard()}</h1>
	{#if panes.length}
		<span class="sub">{m.workbench_agents_summary({ working: running.length, total: panes.length })}</span>
	{/if}
	{#if mode === "agents"}
		<SegmentedControl
			size="sm"
			aria-label={m.mail_show()}
			value={mail.page}
			items={[
				{ value: "activity", label: m.mail_show_activity() },
				{ value: "messages", label: m.mail_show_messages() },
			]}
			onchange={(v) => (mail.page = v as "activity" | "messages")}
		/>
	{/if}
	{#if mode === "agents" && mail.page === "activity"}
		<div class="filters">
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

{#if mode === "dashboard"}
	{#if !panes.length}
		{@render none(m.workbench_agents_none_title())}
	{:else}
		<div class="board">
			{#each columns as col (col.title)}
				{@const items = panes.filter((p) => col.states.includes(p.st?.state ?? "idle"))}
				<section>
					<h2>{col.title} <span>{items.length}</span></h2>
					{#each items as p (p.tab.id)}
						<button class="card" onclick={() => focus(p.tab.id)}>
							<Card padding="sm">
								<div class="row">
									<AgentGlyph state={p.st?.state ?? "idle"} /><AgentLogo agent={p.tab.agent} size={12} /><b>
										{p.tab.agent}
									</b>
								</div>
								<!-- Its own line: beside the name it was cut to "shop / …", which says nothing about where. -->
								<div class="dim place">{where(p.at, p.st?.work_branch, p.unknown)}</div>
								{#if p.st?.prompt}<p class="prompt">{p.st.prompt}</p>{/if}
								{#if p.st?.last_message}<p class="msg">{p.st.last_message}</p>{/if}
								<div class="dim">
									{m.workbench_agents_in_state({ age: age(p.st?.state_started_at ?? p.tab.createdAt) })}
								</div>
							</Card>
						</button>
					{/each}
				</section>
			{/each}
		</div>
	{/if}
{:else if mail.page === "messages"}
	<Lazy load={() => import("#lib/mail/AgentsTalk.svelte")} props={{}} />
{:else if !open.length && !feed.length}
	{@render none(
		repo !== "all" || stateFilter !== "all"
			? m.workbench_agents_feed_no_match()
			: m.workbench_agents_feed_none(),
		repo !== "all" || stateFilter !== "all",
	)}
{:else}
	<div class="feed">
		{#each open as p (p.tab.id)}
			<button class="line pinned" onclick={() => focus(p.tab.id)}>
				<AgentGlyph state={p.st?.state ?? "idle"} /><AgentLogo agent={p.tab.agent} size={12} /><b>
					{p.tab.agent}
				</b><span>
					{where(p.at, p.st?.work_branch, p.unknown)}
				</span>
				<span class="dim">{p.st?.prompt ?? ""}</span>
			</button>
		{/each}
		<!-- Keyed by the entry itself: new ones are prepended, and a row that stays keeps its hover, focus and selection. -->
		{#each feed as e (e)}
			<button class="line" onclick={() => focus(e.tabId, e.worktreeId)}>
				<AgentGlyph state={e.state as AgentState} />
				<span class="time">{dateTime(e.ts, { timeStyle: "medium" })}</span>
				<AgentLogo agent={e.agent} size={12} /><b>{e.agent}</b>
				<span class="where">{where(e.worktreeId)}</span>
				<span class="state">{agentStateLabel(e.state)}</span>
				{#if e.text}<span class="dim">{e.text}</span>{/if}
			</button>
		{/each}
	</div>
{/if}

<style>
	header {
		display: flex;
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
	.where {
		white-space: nowrap;
	}
	/* Both classes: `.dim` below clips to one line, and a card's location must wrap. */
	.dim.place {
		margin-top: 2px;
		white-space: normal;
		overflow-wrap: anywhere;
	}
	.board,
	.feed {
		font-variant-numeric: tabular-nums;
	}
	.board {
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
	.prompt,
	.msg {
		margin: 6px 0 0;
		font-size: 12px;
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
		overflow: hidden;
	}
	.msg {
		color: var(--ca-text-secondary);
	}
	.dim {
		font-size: 11px;
		color: var(--ca-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.feed {
		flex: 1;
		overflow: auto;
		padding: 0 14px 16px;
	}
	.line {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 6px 8px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: inherit;
		text-align: left;
	}
	.line {
		transition: background 120ms ease-out;
	}
	.line:hover {
		background: var(--ca-action-hover);
	}
	.card {
		transition: transform 120ms ease-out;
	}
	.card:active {
		transform: scale(0.99);
	}
	.line.pinned {
		background: color-mix(in oklab, var(--ca-brand-main) 8%, transparent);
	}
	.time {
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
	.state {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
</style>
