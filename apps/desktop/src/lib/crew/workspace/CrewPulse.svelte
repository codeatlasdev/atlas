<script lang="ts">
	/**
	 * CrewPulse — the one quiet line under the first mate that says what the crew is doing now: how many crewmates
	 * work and how many wait for the person (a button into Needs you). With neither it says the crew is quiet, so the
	 * column keeps its height whether or not anyone is busy.
	 */
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import { pulseOf } from "#lib/crew/workspace/pulse.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	// A crewmate that went quiet stops counting as working without any event arriving.
	useNow(30_000);
	const pulse = $derived(
		pulseOf(crew.allCrewmates.map((e) => crewPresence(e.hostKey, e.crewmate).presence.kind)),
	);
</script>

<div class="pulse" role="status">
	{#if crew.allCrewmates.length === 0}
		<!-- Nobody on the crew yet: nothing to be quiet about. -->
	{:else if pulse.quiet}
		<span class="quiet">{m.crew_workspace_pulse_quiet()}</span>
	{:else}
		{#if pulse.working > 0}
			<span class="working">{m.crew_workspace_pulse_working({ count: pulse.working })}</span>
		{/if}
		{#if pulse.working > 0 && pulse.needsYou > 0}<span class="sep" aria-hidden="true">·</span>{/if}
		{#if pulse.needsYou > 0}
			<button class="needs" onclick={() => crewNav.openAttention()}>
				{m.crew_workspace_pulse_needs_you({ count: pulse.needsYou })}
			</button>
		{/if}
	{/if}
</div>

<style>
	.pulse {
		flex: none;
		display: flex;
		align-items: baseline;
		gap: 6px;
		min-height: 20px;
		/* Its own line under the first mate's card, not a caption glued to it. */
		padding: 8px var(--side-gutter) 6px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.quiet {
		color: var(--ca-text-disabled);
	}
	.sep {
		color: var(--ca-text-disabled);
	}
	.needs {
		padding: 0;
		border: none;
		background: none;
		font: inherit;
		font-weight: 600;
		color: var(--ca-semantic-error);
		cursor: default;
	}
	.needs:hover {
		text-decoration: underline;
	}
	.needs:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
		border-radius: 3px;
	}
</style>
