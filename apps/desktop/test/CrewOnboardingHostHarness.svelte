<script lang="ts">
	/** The spot the crew workspace gives its onboarding: an `{#if}` around a lazily loaded overlay, with siblings after it. */
	import Lazy from "#lib/components/Lazy.svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
</script>

<div id="workspace">
	<div id="col-right"></div>
	{#if crewOnboarding.open}
		<Lazy
			load={() => import("#lib/crew/onboarding/CrewOnboarding.svelte")}
			props={{ ondone: () => (crewOnboarding.open = false) }}
		/>
	{/if}
	<div id="palette"></div>
</div>
