<script lang="ts">
	/** The crew dialogs that open over any view: the integrations catalog, the tour and "New task". */
	import Lazy from "#lib/components/Lazy.svelte";
	import Contain from "#lib/errors/Contain.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { place } from "#lib/place/place.svelte.ts";

	// Once opened each stays mounted, so closing animates; before that its code and messages are not loaded.
	let catalogSeen = $state(false);
	let newTaskSeen = $state(false);
	$effect(() => {
		if (place.catalog) catalogSeen = true;
		if (place.newTask) newTaskSeen = true;
	});
	let detail = $state<string | null>(null);
	$effect.pre(() => {
		if (place.catalog) detail = place.catalog.detail;
	});
</script>

{#if catalogSeen}
	<Contain
		where="Integrations"
		variant="overlay"
		identity={!!place.catalog}
		close={() => (place.catalog = null)}
	>
		<Lazy
			load={() => import("#lib/crew/IntegrationsCatalog.svelte")}
			props={{
				open: !!place.catalog,
				detail: place.catalog ? place.catalog.detail : detail,
				onclose: () => (place.catalog = null),
				ondetail: (id: string | null) => (place.catalog = { detail: id }),
			}}
		/>
	</Contain>
{/if}
{#if crewOnboarding.open}
	<Contain
		where="Crew tour"
		variant="overlay"
		identity={crewOnboarding.open}
		close={() => (crewOnboarding.open = false)}
	>
		<!-- Shown once (or on a replay): its screens and messages load when it opens, not at startup. -->
		<Lazy
			load={() => import("#lib/crew/onboarding/CrewOnboarding.svelte")}
			props={{ ondone: () => (crewOnboarding.open = false) }}
		/>
	</Contain>
{/if}
{#if newTaskSeen}
	<Contain where="New task" variant="overlay" identity={place.newTask} close={() => (place.newTask = false)}>
		<Lazy
			load={() => import("#lib/crew/NewTaskDialog.svelte")}
			props={{ open: place.newTask, onclose: () => (place.newTask = false) }}
		/>
	</Contain>
{/if}
