<script lang="ts">
	/**
	 * ProjectPeople: who takes part in the open project besides the agents of this computer: the people of a shared
	 * server and the crewmates of the project. Nothing at all when the person works alone.
	 */
	import { untrack } from "svelte";
	import { UserPlus } from "@lucide/svelte";
	import { dragItem } from "#lib/folders/drag.ts";
	import { crewItem, folders } from "#lib/folders/folders.svelte.ts";
	import SectionHead from "#lib/place/SectionHead.svelte";
	import CrewmateListRow from "#lib/crew/CrewmateListRow.svelte";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import { loadSharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
	import { keepPeopleRoom, peopleRoom } from "#lib/place/peopleRoom.ts";
	import { crewOf, loadOrigins, originRead } from "#lib/place/origins.svelte.ts";
	import { peopleOf } from "#lib/place/people.ts";
	import { publishOrder } from "#lib/place/order.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { ProjectView } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";

	let { project, filter = "" }: { project: ProjectView; filter?: string } = $props();

	const anyCrew = $derived(crew.servers.some((h) => h.crewmates.length > 0 || h.groups?.length));
	$effect(() => {
		if (anyCrew) loadOrigins(store.projects);
	});

	const ready = $derived(crew.settled && (!anyCrew || originRead(project)));
	let height = $state(0);
	$effect(() => {
		if (ready) keepPeopleRoom(project.id, height);
	});

	async function addCrewmate() {
		const { recruit } = await import("#lib/crew/workspace/actions.svelte.ts");
		await recruit.start({ project: { name: project.name, path: project.root } });
	}

	const mates = $derived.by(() => {
		const keys = new Set(crewOf(project).crewmates.map((c) => crewmateKey(c.hostKey, c.id)));
		const list = crew.activeCrewmates.filter((e) => keys.has(crewmateKey(e.hostKey, e.crewmate.id)));
		// The first mate is the one that takes what names nobody: it comes first.
		return list.sort(
			(a, b) =>
				Number(firstMate.is(b.hostKey, b.crewmate.id)) - Number(firstMate.is(a.hostKey, a.crewmate.id)),
		);
	});
	const needle = $derived(filter.trim().toLocaleLowerCase());
	/** The ones in a folder are listed there. */
	const shown = $derived(
		mates.filter(
			(e) =>
				!folders.holding(project.root, crewItem(e.hostKey, e.crewmate.id)) &&
				(!needle || [e.crewmate.name, e.crewmate.role].some((t) => t.toLocaleLowerCase().includes(needle))),
		),
	);

	const hosts = $derived([...new Set(mates.map((e) => e.hostKey))]);
	$effect(() => {
		for (const h of hosts) untrack(() => void loadSharedPeople(h));
	});
	const people = $derived(peopleOf(hosts, crewOf(project).groups));

	$effect(() => {
		const order = shown.map((e) => ({ hostKey: e.hostKey, crewmateId: e.crewmate.id }));
		untrack(() => publishOrder("project", order));
		return () => untrack(() => publishOrder("project", []));
	});

	const onPage = $derived(ws.view === "crew" && crewView.value === "chat" && crewNav.panel === null);
	const on = (hostKey: string, id: string) =>
		onPage && crew.selected?.hostKey === hostKey && crew.selected.crewmateId === id;
</script>

<div
	class="roster"
	bind:clientHeight={height}
	style:min-height={ready ? null : `${peopleRoom(project.id)}px`}
>
	<!-- Nothing at all when the person works alone: no empty team section. -->
	{#if people.length}
		<SectionHead label={m.place_people()} {project} kind="person" />
		<div class="people" role="list">
			{#each people as { hostKey, person, me } (hostKey + person.id)}
				<button
					class="person side-row"
					onclick={() => crewNav.openSettings({ hostKey, section: "people" })}
					title={person.name}
				>
					<span class="letter" aria-hidden="true">{person.name.slice(0, 1).toLocaleUpperCase()}</span>
					<span class="name">{person.name}</span>
					{#if me}<small>{m.chat_by_you()}</small>{/if}
				</button>
			{/each}
		</div>
	{/if}
	<!-- Nobody works while the person is away yet: one row says how to get somebody (first use). -->
	{#if crew.settled && !anyCrew && !needle}
		<span class="side-title first">{m.place_group_crewmates()}</span>
		<button class="person side-row" onclick={() => void addCrewmate()}>
			<UserPlus size={14} />
			<span class="name">{m.place_first_crewmate()}</span>
		</button>
	{/if}
	{#if shown.length}
		<SectionHead label={m.place_group_crewmates()} {project} kind="crewmate" />
		<div class="people" role="list">
			{#each shown as { hostKey, crewmate } (crewmateKey(hostKey, crewmate.id))}
				<div role="listitem" draggable="true" ondragstart={dragItem(crewItem(hostKey, crewmate.id))}>
					<CrewmateListRow
						{hostKey}
						{crewmate}
						compact
						root={project.root}
						active={on(hostKey, crewmate.id)}
						unread={crew.hasUnread(hostKey, crewmate.id)}
						onclick={() => void crewNav.openChat(hostKey, crewmate.id)}
					/>
				</div>
			{/each}
		</div>
	{/if}
</div>

<style>
	.roster {
		display: flex;
		flex: none;
		flex-direction: column;
	}
	.people {
		display: flex;
		flex-direction: column;
		/* The rows of a crewmate have the crew list's gutter: here they start where the project's own rows do. */
		--side-gutter: 30px;
		--side-hit: 12px;
		--face-pad: 4px;
	}
	.first {
		display: flex;
		align-items: center;
		height: 24px;
		margin-top: 4px;
		padding-left: 22px;
	}
	.person {
		display: flex;
		align-items: center;
		gap: 10px;
		height: 30px;
		margin-left: 12px;
		padding: 0 8px 0 10px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.letter {
		display: grid;
		place-items: center;
		flex: none;
		width: 20px;
		height: 20px;
		border-radius: 50%;
		background: color-mix(in oklab, var(--ca-brand-main) 22%, transparent);
		font-size: 10px;
		font-weight: 700;
	}
	.name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	small {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
</style>
