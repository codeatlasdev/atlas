<script lang="ts">
	/** How Onboarding.svelte hosts the tour: mounted while `tourOpen`, gone the moment it ends. */
	import Tour from "#lib/onboarding/Tour.svelte";
	import { onboarding } from "#lib/onboarding/state.svelte.ts";
</script>

{#if onboarding.tourOpen}<Tour />{/if}
