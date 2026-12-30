<script lang="ts">
	/** The crewmates that take part in no project of this computer, at the end of the sidebar. */
	import CrewList from "#lib/place/CrewList.svelte";
	import { crewInProjects, crewOf, loadOrigins } from "#lib/place/origins.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";

	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	let { filter }: { filter: string } = $props();

	const anyCrew = $derived(crew.servers.some((h) => h.crewmates.length > 0 || h.groups?.length));
	$effect(() => {
		if (anyCrew) loadOrigins(store.projects);
	});

	function crewInOpenProject(): Set<string> {
		const open = store.projects.find((p) => p.id === shell.activeId);
		return new Set(open ? crewOf(open).crewmates.map((c) => crewmateKey(c.hostKey, c.id)) : []);
	}
</script>

<!-- Filtering, only the open project's list is on screen: a crewmate of a closed one is found here. -->
<CrewList
	{filter}
	skip={filter.trim() ? crewInOpenProject() : crewInProjects()}
	open={store.loaded && !store.sorted.length}
/>
