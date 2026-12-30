<script lang="ts">
	/** The crewmates that take part in no project of this computer, at the end of the sidebar. */
	import CrewList from "#lib/place/CrewList.svelte";
	import { crewInProjects, loadOrigins } from "#lib/place/origins.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";

	let { filter }: { filter: string } = $props();

	const anyCrew = $derived(crew.servers.some((h) => h.crewmates.length > 0 || h.groups?.length));
	$effect(() => {
		if (anyCrew) loadOrigins(store.projects);
	});
</script>

<CrewList {filter} skip={crewInProjects()} open={store.loaded && !store.sorted.length} />
