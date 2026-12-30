<!-- The crew setup as "Add a crew server" opens it, each time: at the step that asks for the server. -->
<script lang="ts">
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import CrewOnboarding from "#lib/crew/onboarding/CrewOnboarding.svelte";

	let { ondone }: { ondone: () => void } = $props();
	crewOnboarding.start = "connect";
</script>

<CrewOnboarding {ondone} />
