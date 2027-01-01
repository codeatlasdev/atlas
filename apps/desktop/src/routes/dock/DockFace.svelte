<script lang="ts">
	/** One agent's round face: its crewmate face, or the logo of the engine in its terminal. */
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { DockAgent } from "#lib/dock.ts";

	let { agent, size }: { agent: DockAgent; size: number } = $props();
	const seed = $derived(agent.crewmateId ?? agent.conversation);
</script>

<span class="face" style:width="{size}px" style:height="{size}px">
	{#if seed}
		<CrewmateFace
			{seed}
			look={agent.look}
			state={agent.state === "waiting" ? "needs_you" : agent.state === "working" ? "working" : "idle"}
			size={Math.round(size * 0.9)}
		/>
	{:else}
		<AgentLogo agent={agent.agent} size={Math.round(size * 0.55)} />
	{/if}
</span>

<style>
	.face {
		display: grid;
		flex: none;
		place-items: center;
		border-radius: 50%;
		background: color-mix(in oklab, var(--ca-text-primary) 7%, transparent);
	}
</style>
