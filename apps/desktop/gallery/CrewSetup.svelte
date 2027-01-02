<!-- The crew setup as it opens: "Add a crew server" (the dialog) or the first run (the wizard). -->
<script lang="ts">
	import { crewOnboarding, type OnboardingStart } from "#lib/crew/crewOnboarding.svelte.ts";
	import SetupHost from "#lib/crew/onboarding/SetupHost.svelte";

	let { at = "connect" }: { at?: OnboardingStart } = $props();
	// svelte-ignore state_referenced_locally
	crewOnboarding.openAt(at);
</script>

{#if crewOnboarding.open}<SetupHost />{/if}
