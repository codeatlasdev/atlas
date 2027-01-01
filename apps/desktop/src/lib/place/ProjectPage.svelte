<script module lang="ts">
	/** What was typed for each project: kept while another view is on screen. */
	const drafts = $state<Record<string, string>>({});
</script>

<script lang="ts">
	/**
	 * The open project's page: what waits for the person, with its answers; what is being worked on now, one row per
	 * piece of work whoever does it and wherever (the person's first); what comes next and what was done, folded. Alone,
	 * it is the agents of this computer and the ways to start one.
	 */
	import { onMount, untrack } from "svelte";
	import { Button, DropdownMenu, DropdownMenuItem, Skeleton } from "@codeatlasdev/ui";
	import {
		ArrowUp,
		ChevronRight,
		Columns3,
		Ellipsis,
		Eye,
		EyeOff,
		MessageSquare,
		Network,
		UserPlus,
		X,
	} from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { loadSharedPeople } from "#lib/crew/people/people.svelte.ts";
	import AddMenu from "#lib/place/AddMenu.svelte";
	import { peopleOf } from "#lib/place/people.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { hostingPlaces } from "#lib/place/places.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { runOn } from "#lib/computers/runOn.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import FaceMark from "#lib/crew/FaceMark.svelte";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import { presenceLabel } from "#lib/crew/status/presence.ts";
	import PauseBanner from "#lib/crew/PauseBanner.svelte";
	import { dateTime, upperFirst } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import GroupMenu from "#lib/place/GroupMenu.svelte";
	import { useFirstRead } from "#lib/place/firstRead.svelte.ts";
	import { crewOf, loadOrigins, originRead } from "#lib/place/origins.svelte.ts";
	import { projectRows, type Mate, type Row } from "#lib/place/rows.ts";
	import WaitingRows from "#lib/place/WaitingRows.svelte";
	import { crewSees } from "#lib/place/crewSees.svelte.ts";
	import type { TalkTo } from "#lib/place/ProjectTalk.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import WorkRow from "#lib/place/WorkRow.svelte";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { openAgents, pastSessions, showTab } from "#lib/stores/openAgents.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	const project = $derived.by(() => {
		const cur = store.current;
		return cur?.parent ? store.projects.find((p) => p.id === cur.parent) : cur;
	});

	const anyCrew = $derived(crew.servers.some((h) => h.crewmates.length > 0 || h.groups?.length));
	$effect(() => {
		if (anyCrew) loadOrigins(store.projects);
	});
	const team = $derived(project ? crewOf(project) : { crewmates: [], groups: [] });
	const teamKeys = $derived(new Set(team.crewmates.map((c) => crewmateKey(c.hostKey, c.id))));
	const mates = $derived<Mate[]>(
		crew.activeCrewmates
			.filter((e) => teamKeys.has(crewmateKey(e.hostKey, e.crewmate.id)))
			.map((e) => ({ ...e, tasks: crew.boardTasks.get(crewmateKey(e.hostKey, e.crewmate.id)) ?? [] })),
	);
	const groups = $derived(
		team.groups.flatMap((ref) => {
			const g = crew.servers.find((h) => h.key === ref.hostKey)?.groups?.find((g) => g.id === ref.id);
			return g ? [{ hostKey: ref.hostKey, ...g }] : [];
		}),
	);
	const goal = $derived(groups.find((g) => g.mission)?.mission);

	// The tasks of the project's crewmates, read when the page shows them and again when the team changes.
	const teamList = $derived([...teamKeys].sort().join("\n"));
	$effect(() => {
		if (!teamList) return;
		// Watched while the page shows them, as the board does: what a crewmate takes or ends moves its row.
		untrack(() => {
			crew.boardOpen = true;
			void crew.loadBoardTasks();
		});
		return () => {
			crew.boardOpen = false;
		};
	});
	onMount(() => {
		void crew.loadAttention();
	});

	const mine = $derived(openAgents().filter((a) => a.repoId === project?.id));
	const waitingAgents = $derived(mine.filter((a) => a.state === "blocked" || a.state === "waiting"));
	const waitingCrew = $derived(
		crew.attentionEntries.filter(
			(x) => teamKeys.has(crewmateKey(x.hostKey, x.entry.crewmateId)) && x.entry.ready !== 0,
		),
	);

	const clock = useNow(15_000);
	const today = $derived(new Date(clock.now).setHours(0, 0, 0, 0));
	const past = $derived(
		pastSessions(ws.doc.feed, openAgents()).filter((e) => ws.worktree(e.worktreeId)?.repoId === project?.id),
	);
	/** The live step, or what it is in a word while there is none. */
	function step(mate: Mate): string {
		const { presence, step } = crewPresence(mate.hostKey, mate.crewmate);
		return step || presenceLabel(presence);
	}
	const rows = $derived(projectRows(mine, past, mates, today, step, off));
	// The steps of what runs now, for one that started before the page was open.
	$effect(() => {
		for (const { crewmate } of mates) {
			const task = crewmate.running_task?.id;
			if (task) untrack(() => crew.ensureRun(crewmate.id, task));
		}
	});
	const waiting = $derived(waitingAgents.length + waitingCrew.length);
	const idle = $derived(!rows.working.length && !waiting);
	const first = useFirstRead(() => !anyCrew || !project || originRead(project));

	// What the crew did arrives above the worktrees: they are drawn once it is in, so they never jump.
	let settled = $state(false);
	$effect(() => {
		if (first.done && !(mates.length && crew.boardLoading) && !(writable && !mail.asked)) settled = true;
	});

	let nextOpen = $state(false);
	let doneOpen = $state(false);

	const age = (ts: number) => {
		if (!ts) return "";
		const s = Math.max(0, Math.floor((clock.now - ts) / 1000));
		return s < 60 ? `${s}s` : s < 3600 ? `${Math.floor(s / 60)}m` : `${Math.floor(s / 3600)}h`;
	};

	// Whether the crew of each server sees the person's agents: asked only when there is a server, and again while the
	// page is up, since a server drops and returns.
	const servers = $derived(crew.servers.filter((h) => h.key !== ""));
	const dir = $derived(project && !project.host && servers.length ? project.root : "");
	$effect(() => {
		void clock.now;
		if (dir) untrack(() => void crewSees.load(dir));
	});
	const sees = $derived(dir ? crewSees.of(dir) : []);
	const seenBy = $derived(sees.filter((s) => s.on && !s.why));
	let seesOpen = $state(false);

	/** When this page saw a server's line drop. Unknown for one that was already off. */
	const dropped = $state<Record<string, number>>({});
	const up = new Set<string>();
	$effect(() => {
		for (const h of servers) {
			const state = crew.connOf(h);
			if (state === "ok") {
				up.add(h.key);
				untrack(() => delete dropped[h.key]);
			} else if (state === "unreachable" && up.delete(h.key)) dropped[h.key] = Date.now();
		}
	});

	function off(mate: Mate): boolean {
		const server = mate.hostKey && crew.servers.find((h) => h.key === mate.hostKey);
		return !!server && crew.connOf(server) === "unreachable";
	}

	/** Where a crewmate lives and what it does now. A computer that is off says so: nothing is said to have ended. */
	function doing(mate: Mate): string {
		const at = mate.hostKey ? crewServerLabel(mate.hostName) : here;
		if (off(mate)) {
			const since = dropped[mate.hostKey];
			return `${at} · ${since ? m.place_computer_off_since({ time: dateTime(since, { hour: "2-digit", minute: "2-digit" }) }) : m.place_computer_off()}`;
		}
		const { presence, step } = crewPresence(mate.hostKey, mate.crewmate);
		const task = mate.tasks.find((t) => t.id === mate.crewmate.running_task?.id);
		return `${at} · ${step || task?.prompt.trim().split("\n", 1)[0] || presenceLabel(presence)}`;
	}

	// Messages: who the box writes to, and what the page hands the list.
	let to = $state<TalkTo | null>(null);
	const talkMates = $derived(
		mates.map((x) => ({ hostKey: x.hostKey, hostName: x.hostName, name: x.crewmate.name })),
	);
	const talkTabs = $derived(ws.doc.tabs.filter((t) => ws.worktree(t.worktreeId)?.repoId === project?.id));
	/** Whether there is somebody here to write to, or to have written to: a crewmate, or an agent's tab. */
	const writable = $derived(mates.length > 0 || talkTabs.some((t) => t.agent || t.conversation));
	const messageAgent = (row: Row) =>
		row.kind === "agent" ? () => (to = { tab: row.agent.tab, label: row.title }) : null;

	const here = $derived(upperFirst(m.common_os_your_computer()));
	/** The computer a worktree is on, by its name; this one says so. */
	function computerOf(id: string): string {
		const at = store.projects.find((p) => p.id === id);
		return computers.elsewhere(at?.computer)?.name ?? at?.host?.replace(/^ssh:/, "") ?? here;
	}
	function where(row: Row): string {
		if (row.kind === "crew") return row.mate.hostKey ? row.mate.hostName : here;
		const id = row.kind === "agent" ? row.agent.at : row.entry.worktreeId;
		const w = ws.worktree(id);
		return w && !w.isMain ? `${computerOf(id)} · ${w.name}` : computerOf(id);
	}

	function open(row: Row) {
		if (row.kind === "agent") return showTab(row.agent.tab);
		if (row.kind === "crew") return void crewNav.openChat(row.mate.hostKey, row.mate.crewmate.id, row.taskId);
		const t = ws.tab(row.entry.tabId);
		if (t) return showTab(t);
		if (ws.worktree(row.entry.worktreeId)) toWorkbench(row.entry.worktreeId);
	}

	function toWorkbench(id = ws.selected?.id) {
		ws.view = "worktree";
		if (!id) return;
		store.selected = id;
		ws.select(id);
	}

	/** What the person typed is the first thing an agent of the usual kind is asked, in this project. */
	const agentLabel = $derived(
		agents.list.find((a) => a.id === agents.defaultAgent)?.label ??
			builtinAgent(agents.defaultAgent)?.label ??
			agents.defaultAgent,
	);
	/** Where the box starts it: the project's selected worktree, else the project. */
	const target = $derived(ws.selected?.repoId === project?.id ? ws.selected!.id : (project?.id ?? ""));
	/** The computer named under the box: the one `Run on` chose for it, which is where it will start. */
	const startsOn = $derived.by(() => {
		if (!computers.several) return computerOf(target);
		const chosen = runOn(target, store.projects, computers.list, computers.remembered, Date.now()).chosen;
		return chosen && !chosen.computer.here ? chosen.computer.name : computerOf(target);
	});
	async function ask(e: SubmitEvent) {
		e.preventDefault();
		if (!project) return;
		const repo = project.id;
		// Where `Run on` says; what was typed stays in the box when nothing can start there.
		const { startIn } = await import("#lib/computers/startIn.ts");
		const there = await startIn(target);
		if (!there) return;
		toWorkbench(there);
		const prompt = drafts[repo]?.trim();
		// The words go only once an agent has them: a launch that fails keeps them.
		if (await agents.launch(there, undefined, { ask: true, ...(prompt ? { prompt } : {}) }))
			drafts[repo] = "";
	}
	const serverKeys = $derived([...new Set(mates.map((mate) => mate.hostKey))]);
	$effect(() => {
		for (const h of serverKeys) untrack(() => void loadSharedPeople(h));
	});
	const people = $derived(peopleOf(serverKeys, team.groups));

	const DISMISSED = "atlas.place.inviteDismissed";
	let dismissed = $state(localStorage.getItem(DISMISSED) === "1");
	function dismiss() {
		localStorage.setItem(DISMISSED, "1");
		dismissed = true;
	}
	/** On this computer when it can host one, else on the first server that can; with neither, a server comes first. */
	async function firstCrewmate() {
		const [first] = await hostingPlaces();
		if (!first) return crewOnboarding.openAt("connect");
		if (project)
			await recruit.start({ hostKey: first.id, project: { name: project.name, path: project.root } });
	}
	const addCrewmate = () =>
		project && void recruit.start({ project: { name: project.name, path: project.root } });
</script>

{#if project}
	<section class="project-page" aria-labelledby="project-title">
		<ViewHeader>
			{#snippet start()}
				<ShowSidebar />
				<ProjectIcon id={project.id} size={18} />
				<h2 id="project-title">{project.name}</h2>
			{/snippet}
			{#snippet end()}
				{#each groups as g (g.hostKey + g.id)}
					<GroupMenu hostKey={g.hostKey} id={g.id} name={g.name} />
				{/each}
				<!-- Its room is kept while there is no crew, so nothing beside it moves when one arrives. -->
				<span class:absent={!mates.length}>
					<DropdownMenu align="end">
						{#snippet triggerChild(props)}
							<button {...props} class="more" aria-label={m.shell_project_header_project_menu()}>
								<Ellipsis size={16} aria-hidden="true" />
							</button>
						{/snippet}
						{#if sees.length}
							<DropdownMenuItem onclick={() => (seesOpen = true)}>
								{#snippet icon()}<Eye size={13} />{/snippet}
								{m.place_sees_title()}
							</DropdownMenuItem>
						{/if}
						<DropdownMenuItem onclick={() => showView("board")}>
							{#snippet icon()}<Columns3 size={13} />{/snippet}
							{m.crew_workspace_view_bar_board()}
						</DropdownMenuItem>
						<DropdownMenuItem onclick={() => showView("organization")}>
							{#snippet icon()}<Network size={13} />{/snippet}
							{m.crew_org_title()}
						</DropdownMenuItem>
					</DropdownMenu>
				</span>
				<Button size="sm" variant="ghost" onclick={() => toWorkbench()}>{m.place_open_workbench()}</Button>
			{/snippet}
		</ViewHeader>
		<div class="body">
			<div class="column">
				{#if mates.length}<PauseBanner />{/if}
				{#if goal}<h1>{goal}</h1>{/if}

				<!-- Who takes part, each one click from their page. The line has its room from the first frame, so nothing
				     below moves when the crew arrives; alone it holds one worded "Add", where a name would be. -->
				<ul class="participants">
					{#each people as { hostKey, person, me } (hostKey + person.id)}
						<li>
							<button onclick={() => crewNav.openSettings({ hostKey, section: "people" })}>
								<span class="letter" aria-hidden="true">{person.name.slice(0, 1).toLocaleUpperCase()}</span>
								{person.name}{#if me}<small>{m.chat_by_you()}</small>{/if}
							</button>
						</li>
					{/each}
					{#each mates as mate (crewmateKey(mate.hostKey, mate.crewmate.id))}
						{@const { presence } = crewPresence(mate.hostKey, mate.crewmate)}
						<li>
							<button
								class="mate"
								title={[
									mate.crewmate.name,
									mate.hostKey ? crewServerLabel(mate.hostName) : here,
									presenceLabel(presence),
								].join(" · ")}
								onclick={() => void crewNav.openChat(mate.hostKey, mate.crewmate.id)}
							>
								<span class="face">
									<FaceMark seed={mate.crewmate.id} look={mate.crewmate.look} state="idle" size={20} />
									<span class="presence"><PresenceChip variant="dot" {presence} /></span>
								</span>
								<span class="name">{mate.crewmate.name}</span>
								<small class="doing">{doing(mate)}</small>
							</button>
							<button
								class="message"
								aria-label={m.place_message_named({ name: mate.crewmate.name })}
								title={m.place_message()}
								onclick={() =>
									(to = {
										mate: { hostKey: mate.hostKey, hostName: mate.hostName, name: mate.crewmate.name },
									})}
							>
								<MessageSquare size={13} aria-hidden="true" />
							</button>
						</li>
					{/each}
					<!-- Once it is known who is there, and at the end: the crew does not push it from under the pointer. -->
					{#if first.done}
						{@const alone = !people.length && !mates.length}
						<li class:add={!alone}><AddMenu {project} worded={alone} /></li>
					{/if}
				</ul>

				{#if !first.done}
					<div aria-busy="true" aria-label={m.common_state_loading()}>
						<Skeleton variant="rounded" height={44} />
					</div>
				{:else}
					<!-- The person's main action comes first, before the lists that grow. -->
					<form class="composer atlas-field" onsubmit={ask}>
						<input
							bind:value={() => drafts[project.id] ?? "", (v) => (drafts[project.id] = v)}
							placeholder={m.place_ask_placeholder()}
							aria-label={m.place_ask_placeholder()}
						/>
						<span class="with">
							<AgentLogo agent={agents.defaultAgent} size={14} />
							{agentLabel} · {startsOn}
						</span>
						<button class="send" type="submit" aria-label={m.shell_commands_new_agent_session()}>
							<ArrowUp size={15} />
						</button>
					</form>

					{#if waiting}
						<section aria-labelledby="waiting-title">
							<h3 id="waiting-title">{m.chat_decision_region()} <span>{waiting}</span></h3>
							<WaitingRows agents={waitingAgents} entries={waitingCrew} />
						</section>
					{/if}

					<section aria-labelledby="working-title">
						<div class="head">
							<h3 id="working-title">
								{m.place_working_title()}
								{#if rows.working.length}<span>{rows.working.length}</span>{/if}
							</h3>
							<!-- One mark for all of the person's agents, and the way to its switches. -->
							{#if sees.length}
								<button class="sees" onclick={() => (seesOpen = true)}>
									{#if seenBy.length}
										<Eye size={13} aria-hidden="true" />{m.place_seen_yes({
											servers: seenBy.map((s) => crewServerLabel(s.name)).join(", "),
										})}
									{:else}
										<EyeOff size={13} aria-hidden="true" />{m.place_seen_no()}
									{/if}
								</button>
							{/if}
						</div>
						{#each rows.working as row (row.id)}
							<WorkRow
								{row}
								where={where(row)}
								age={age(row.since)}
								onopen={() => open(row)}
								onmessage={messageAgent(row)}
							/>
						{/each}
						{#if idle}<p class="none">{m.place_nothing_running()}</p>{/if}
					</section>

					{#if rows.away.length}
						<section aria-labelledby="away-title">
							<h3 id="away-title">{m.chat_wire_last_seen_working()} <span>{rows.away.length}</span></h3>
							{#each rows.away as row (row.id)}
								<WorkRow
									{row}
									where={where(row)}
									age={age(row.since)}
									onopen={() => open(row)}
									onmessage={null}
								/>
							{/each}
						</section>
					{/if}

					{#if seesOpen}
						<Lazy
							load={() => import("#lib/place/CrewSeesDialog.svelte")}
							props={{ dir, onclose: () => (seesOpen = false) }}
						/>
					{/if}

					<!-- Nobody works while the person is away yet: one row, until the person has one or says no. -->
					{#if crew.settled && !anyCrew && !dismissed}
						<aside class="invite">
							<FaceMark seed="nami" state="idle" size={28} />
							<p>{m.place_invite_body()}</p>
							<Button size="sm" variant="outlined" onclick={() => void firstCrewmate()}>
								{m.crew_workspace_sidebar_header_new_crewmate()}
							</Button>
							<button class="dismiss" aria-label={m.common_action_close()} onclick={dismiss}>
								<X size={14} />
							</button>
						</aside>
					{/if}

					{#if rows.next.length}
						<section>
							<button class="fold" aria-expanded={nextOpen} onclick={() => (nextOpen = !nextOpen)}>
								<ChevronRight size={13} class="chev {nextOpen ? 'open' : ''}" />
								{m.place_next_title()} <span>{rows.next.length}</span>
								{#if !nextOpen}<small>{rows.next[0]!.title}</small>{/if}
							</button>
							{#if nextOpen}
								{#each rows.next as row (row.id)}
									<WorkRow {row} quiet where={where(row)} age="" onopen={() => open(row)} />
								{/each}
							{/if}
						</section>
					{/if}

					{#if rows.done.length}
						<section>
							<button class="fold" aria-expanded={doneOpen} onclick={() => (doneOpen = !doneOpen)}>
								<ChevronRight size={13} class="chev {doneOpen ? 'open' : ''}" />
								{m.place_done_title()} <span>{rows.done.length}</span>
								{#if !doneOpen}<small>{rows.done[0]!.title}</small>{/if}
							</button>
							{#if doneOpen}
								{#each rows.done as row (row.id)}
									<WorkRow {row} quiet where={where(row)} age={age(row.since)} onopen={() => open(row)} />
								{/each}
							{/if}
						</section>
					{/if}
					<!-- The messages are read after the page stands; the worktrees wait for them, so nothing is pushed. -->
					{#if writable}
						<Lazy
							load={() => import("#lib/place/ProjectTalk.svelte")}
							props={{ mates: talkMates, tabs: talkTabs, to, onclose: () => (to = null) }}
						/>
					{/if}
					{#if settled && store.projects.some((p) => p.parent === project.id)}
						<Lazy load={() => import("#lib/place/ProjectWorktrees.svelte")} props={{ project }} />
					{/if}
				{/if}
			</div>
		</div>
	</section>
{/if}

<style>
	.project-page {
		flex: 1;
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	h2 {
		margin: 0;
		font-size: 14px;
		font-weight: 650;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		/* A scrollbar that takes room (a mouse) never pushes the page aside when the lists arrive. */
		scrollbar-gutter: stable;
		padding: 16px 24px 32px;
	}
	.column {
		display: flex;
		flex-direction: column;
		gap: 22px;
		max-width: 920px;
		margin-inline: auto;
	}
	h1 {
		margin: 4px 10px 0;
		font-size: 20px;
		font-weight: 650;
		letter-spacing: -0.01em;
		text-wrap: balance;
	}
	h3 {
		margin: 0 0 6px;
		padding: 0 10px;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	h3 span,
	.fold span {
		font-weight: 500;
		margin-left: 4px;
		font-variant-numeric: tabular-nums;
	}
	.none {
		margin: 0;
		padding: 4px 10px 0;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.composer {
		position: sticky;
		top: 0;
		z-index: 1;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 8px 8px 8px 14px;
		/* The look of every field (`.atlas-field`), but filled: the lists pass under it. */
		--ca-field-bg: var(--ca-surface-sunken);
	}
	.composer input {
		flex: 1;
		min-width: 0;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		outline: none;
	}
	.with {
		line-height: 16px;
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
		/* A whole number of pixels: centred beside its mark the same in every row. */
		line-height: 16px;
	}
	/* Between the two halves of a pixel the composer can rest on. */
	.with :global(.logo) {
		position: relative;
		top: 0.375px;
	}
	.send {
		display: inline-grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border: 0;
		border-radius: 8px;
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
	}
	.invite {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 10px;
		border-radius: 12px;
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.invite p {
		flex: 1;
		min-width: 0;
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.dismiss,
	.more {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.dismiss:hover,
	.more:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.absent {
		visibility: hidden;
	}
	.participants {
		/* The room of a crewmate's chip, kept before there is one. */
		min-height: 30px;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px;
		min-height: 30px;
		margin: -10px 0 0;
		padding: 0 4px;
		list-style: none;
	}
	.participants button:not(:global(.plus), .message) {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		height: 30px;
		padding: 0 8px 0 6px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
	}
	.participants button:not(:global(.plus), .message):hover {
		background: var(--ca-action-hover);
	}
	/* A chip with an edge reads as something to press. */
	.participants button.mate {
		margin: 0 3px;
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.face {
		position: relative;
		display: inline-flex;
	}
	.presence {
		position: absolute;
		right: -3px;
		bottom: -3px;
		display: inline-flex;
	}
	.add {
		margin-left: auto;
	}
	.participants small {
		color: var(--ca-text-secondary);
	}
	.participants li {
		display: flex;
		align-items: center;
		min-width: 0;
		max-width: 100%;
	}
	.mate .name {
		white-space: nowrap;
	}
	/* One width whatever it says: what arrives late or changes moves nothing beside it. */
	.doing {
		width: 22ch;
		text-align: left;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.message {
		display: inline-flex;
		flex: none;
		padding: 6px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.message:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
	}
	.sees {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
		margin-bottom: 6px;
		padding: 2px 8px;
		border: 0;
		border-radius: 7px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.sees:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.letter {
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border-radius: 50%;
		background: color-mix(in oklab, var(--ca-brand-main) 22%, transparent);
		font-size: 11px;
		font-weight: 700;
	}
	.fold {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		min-width: 0;
		padding: 6px 10px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
		text-align: left;
	}
	.fold:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.fold small {
		min-width: 0;
		margin-left: 8px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 400;
		font-size: 12px;
	}
	.fold :global(.chev) {
		flex: none;
		transition: transform var(--dur-fast) var(--ease);
	}
	.fold :global(.chev.open) {
		transform: rotate(90deg);
	}
	@media (prefers-reduced-motion: reduce) {
		.fold :global(.chev) {
			transition: none;
		}
	}
</style>
