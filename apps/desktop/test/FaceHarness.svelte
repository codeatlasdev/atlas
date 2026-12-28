<script lang="ts">
	// A crewmate face whose state, send signal and well-done signal a test can move after it mounted.
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { CrewmateState } from "#lib/crew/crewmateFace.ts";

	let {
		api,
		state: first = "idle",
		lively = false,
	}: { api: Record<string, (v?: never) => void>; state?: CrewmateState; lively?: boolean } = $props();
	let current = $state<CrewmateState>(first);
	let ack = $state(0);
	let cheer = $state(0);
	api.state = (v) => (current = v as unknown as CrewmateState);
	api.ack = () => ack++;
	api.cheer = () => cheer++;
</script>

<CrewmateFace seed="a" state={current} {ack} {cheer} {lively} size={40} />
