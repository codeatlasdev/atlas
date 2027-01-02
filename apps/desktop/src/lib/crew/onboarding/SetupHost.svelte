<!--
  The crew server setup while it is on screen: the flow (kept between openings) and the shape it was opened in, the
  first run's wizard or the "Add a crew server" dialog. Both draw the same connect form and steps.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { registerFact } from "#lib/errors/facts.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { setupFlow } from "./onboarding.svelte.ts";
	import "./onboarding.css";

	const ob = setupFlow();
	const shape = crewOnboarding.shape;
	// Debug builds expose the stores as `window.__atlas`; the flow goes there too, so a measurement script can put it in a state.
	const dbg = (window as unknown as { __atlas?: Record<string, unknown> }).__atlas;
	if (dbg) dbg.crewOb = ob;
	// An error report says which step of the setup was up.
	onMount(() => registerFact("Crew setup", () => `${shape}, step ${ob.step}`));

	// Effects that follow the flow state: detect the SSH key (and look again when the address or the key changes),
	// promote an old root@host server, check the engines, and stream the sign-in terminal.
	$effect(() => ob.checkSshKey());
	$effect(() => ob.watchKey());
	$effect(() => ob.promoteOldServer());
	$effect(() => ob.checkEngines());
	$effect(() => ob.watchSigninPty());
	$effect(() => () => ob.park());
</script>

{#if shape === "wizard"}
	<Lazy load={() => import("./CrewOnboarding.svelte")} props={{ ob }} />
{:else}
	<Lazy load={() => import("./AddServerDialog.svelte")} props={{ ob }} />
{/if}
