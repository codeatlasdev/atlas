<script lang="ts">
	/** The face of a member: a crewmate's own, or the engine's mark for a chat. */
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { item, agent, size = 20 }: { item: string; agent: string; size?: number } = $props();

	const mate = $derived.by(() => {
		if (!item.startsWith("crewmate:")) return undefined;
		const id = item.slice(item.lastIndexOf("/") + 1);
		return crew.activeCrewmates.find((e) => e.crewmate.id === id)?.crewmate;
	});
</script>

<span class="face" class:mate={!!mate} style:width="{size}px" style:height="{size}px" aria-hidden="true">
	{#if mate}
		<CrewmateFace seed={mate.id} look={mate.look} state="idle" {size} />
	{:else}
		<AgentLogo {agent} size={Math.round(size * 0.7)} />
	{/if}
</span>

<style>
	.face {
		display: inline-grid;
		flex: none;
		place-items: center;
	}
	/* The globe is drawn low in its box. */
	.mate {
		translate: 0 -1.5px;
	}
</style>
