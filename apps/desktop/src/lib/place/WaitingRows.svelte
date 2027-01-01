<script lang="ts">
	/**
	 * The rows of "waiting for you": the agents of this computer that stopped for an answer, then what the crew waits
	 * for (held calls, questions, parked cards, budget stops, failed tasks, pull requests ready), each answered where it
	 * stands or one click from where it is answered.
	 */
	import { onMount, untrack } from "svelte";
	import { ChevronRight } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { clock } from "#lib/clock.svelte.ts";
	import { ageMs, type AttentionEntry } from "#lib/crew/attention.ts";
	import AttentionActions from "#lib/crew/board/AttentionActions.svelte";
	import FaceMark from "#lib/crew/FaceMark.svelte";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { loadOrigins, projectOfMate } from "#lib/place/origins.svelte.ts";
	import { deliveriesText } from "#lib/crew/chat/taskNotes.ts";
	import { fmtElapsed } from "#lib/crew/chat/taskView.ts";
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { answerMeaning, attentionTitle, whoLine } from "#lib/crew/run/attentionText.ts";
	import { heldCall } from "#lib/crew/run/heldCall.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { showTab, type OpenAgent } from "#lib/stores/openAgents.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let {
		agents,
		entries,
		everyone = false,
	}: {
		agents: OpenAgent[];
		entries: { hostKey: string; entry: AttentionEntry; readAt: number }[];
		/** Say whom each crew entry is for, on a server with members. */
		everyone?: boolean;
	} = $props();

	// An age is what was said when the list was read plus the time since: it ticks while the list sits unchanged.
	let now = $state(Date.now());
	onMount(() => clock.every(30_000, () => (now = Date.now())));

	const project = (id: string) => store.projects.find((p) => p.id === id)?.name ?? "";
	const there = (worktreeId: string) => computers.elsewhere(ws.worktree(worktreeId)?.computer)?.name;

	const away = (hostKey: string) => {
		const server = hostKey && crew.servers.find((h) => h.key === hostKey);
		return !!server && crew.connOf(server) === "unreachable";
	};

	$effect(() => {
		if (entries.length) loadOrigins(store.projects);
	});

	// Oldest first, whoever waits.
	const items = $derived(
		[
			...agents.map((a) => ({ key: a.tab.id, since: a.since, a, x: null })),
			...entries.map((x) => ({ key: `${x.hostKey}:${x.entry.id}`, since: x.entry.since, a: null, x })),
		].sort((p, q) => p.since - q.since),
	);

	/** The task a crew entry is about: its question is there, not in the list of what waits. */
	const taskOf = (hostKey: string, e: AttentionEntry) =>
		crew.boardTasks.get(crewmateKey(hostKey, e.crewmateId))?.find((t) => t.id === e.taskId);
	const read = new Set<string>();
	$effect(() => {
		for (const { hostKey, entry } of entries) {
			if ((entry.kind !== "question" && entry.kind !== "card") || read.has(entry.id)) continue;
			read.add(entry.id);
			untrack(() => void (taskOf(hostKey, entry) || crew.refreshCrewmateBoardTasks(entry.crewmateId)));
		}
	});

	function open(hostKey: string, crewmateId: string, taskId: string) {
		void crewNav.openChat(hostKey, crewmateId, taskId);
	}
</script>

<ul>
	{#each items as { key, a, x } (key)}
		{#if a}
			<li data-kind="agent">
				<div class="item">
					<button class="entry" onclick={() => showTab(a.tab)}>
						<span class="face agent" aria-hidden="true"><AgentLogo agent={a.agent} size={18} /></span>
						<span class="what">{a.name}</span>
						<span class="means">{[project(a.repoId), there(a.at), a.said].filter(Boolean).join(" · ")}</span>
						<span class="age"
							>{m.crew_run_attention_waiting({ age: fmtElapsed(Math.max(0, now - a.since)) })}</span
						>
						<ChevronRight class="go" size={16} aria-hidden="true" />
					</button>
					<div class="act">
						<Button size="sm" onclick={() => showTab(a.tab)}
							>{a.state === "blocked" ? m.crew_run_attention_review() : m.place_answer()}</Button
						>
					</div>
				</div>
			</li>
		{:else if x}
			{@const { hostKey, entry, readAt } = x}
			{@const task = taskOf(hostKey, entry)}
			{@const mate = crew.allCrewmates.find(
				(x) => x.hostKey === hostKey && x.crewmate.id === entry.crewmateId,
			)?.crewmate}
			{@const held = heldCall(entry, mate)}
			{@const off = away(hostKey)}
			{@const title = attentionTitle(entry, task, held)}
			<li data-kind={entry.kind}>
				<div class="item">
					<button
						class="entry"
						aria-label={m.crew_run_attention_open({ name: entry.crewmateName })}
						onclick={() => open(hostKey, entry.crewmateId, entry.taskId)}
					>
						<span class="face" aria-hidden="true">
							<FaceMark seed={entry.crewmateId} look={mate?.look} state="needs_you" size={28} />
						</span>
						<span class="what">{title}</span>
						<span class="means">
							{[
								entry.crewmateName,
								off ? m.place_computer_off() : undefined,
								projectOfMate(hostKey, entry.crewmateId),
								// A question or a command shown in full says what answering takes.
								title === attentionTitle(entry) ? answerMeaning(entry) : undefined,
								whoLine(entry, sharedPeople(hostKey)?.people, everyone),
								deliveriesText({ deliveries: entry.unreached }, entry.forMember),
							]
								.filter(Boolean)
								.join(" · ")}
						</span>
						<span class="age">
							{m.crew_run_attention_waiting({ age: fmtElapsed(ageMs(entry, readAt, now)) })}
						</span>
						<ChevronRight class="go" size={16} aria-hidden="true" />
					</button>
					<!-- A server that does not answer takes no answer. -->
					{#if !off}
						<div class="act">
							<AttentionActions
								{hostKey}
								{entry}
								{held}
								onopen={() => open(hostKey, entry.crewmateId, entry.taskId)}
							/>
						</div>
					{/if}
				</div>
			</li>
		{/if}
	{/each}
</ul>

<style>
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.item {
		box-sizing: border-box;
		width: 100%;
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 10px 14px;
		border-radius: 12px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.item:hover {
		background: var(--ca-vibrancy-fill);
	}
	.act {
		flex: none;
	}
	.act:empty {
		display: none;
	}
	.entry {
		all: unset;
		box-sizing: border-box;
		flex: 1;
		min-width: 0;
		cursor: pointer;
		display: grid;
		grid-template-columns: 32px minmax(0, 1fr) auto 16px;
		grid-template-areas:
			"face what age go"
			"face means age go";
		column-gap: 12px;
		row-gap: 2px;
	}
	.entry:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	li[data-kind="failed"] .what {
		color: var(--ca-semantic-error);
	}
	.entry :global(.go) {
		grid-area: go;
		align-self: center;
		color: var(--ca-text-secondary);
	}
	.entry:hover :global(.go),
	.entry:focus-visible :global(.go) {
		color: var(--ca-text-primary);
	}
	.what,
	.means {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* What is allowed here is read here, to its end. */
	li[data-kind="approval"] .what {
		white-space: normal;
		overflow-wrap: anywhere;
	}
	.what {
		grid-area: what;
		font-weight: 600;
		font-size: 13.5px;
		color: var(--ca-text-primary);
	}
	.means {
		grid-area: means;
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.age {
		grid-area: age;
		align-self: center;
		color: var(--ca-text-secondary);
		font-size: 12px;
		font-variant-numeric: tabular-nums;
	}
	.face {
		grid-area: face;
		align-self: center;
		display: grid;
		place-items: center;
		width: 32px;
		height: 32px;
	}
	.face.agent {
		border-radius: 50%;
		background: var(--ca-vibrancy-fill);
	}
</style>
