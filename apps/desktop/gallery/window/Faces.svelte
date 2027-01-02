<script lang="ts">
	/** The sample project's crewmates, each in each state, at a size where hands, tools and clothes are drawn. */
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { CAST } from "./story.ts";

	const STATES = { idle: "idle", working: "working", asks: "needs_you", asleep: "offline" } as const;
</script>

<div data-faces>
	{#each Object.entries(CAST) as [name, look] (name)}
		{#each Object.entries(STATES) as [file, state] (file)}
			<span data-face="{name}-{file}"><CrewmateFace seed={name} {state} {look} size={240} /></span>
		{/each}
	{/each}
</div>

<style>
	div {
		display: flex;
		flex-wrap: wrap;
	}
</style>
