<!-- The crew at a glance, on the panel with no crewmate open: each face, its name and what it is doing, those who wait
     for the person first. A card opens its chat. -->
<script lang="ts">
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	/** Who waits for the person, then who works, then the rest, in the crew's own order. */
	const RANK: Record<string, number> = { needs_you: 0, working: 1 };
	const cards = $derived(
		crew.activeCrewmates
			.map(({ hostKey, crewmate }) => {
				const live = crewPresence(hostKey, crewmate);
				return { hostKey, crewmate, ...live, face: crewFace(hostKey, crewmate, live.presence) };
			})
			.sort((a, b) => (RANK[a.presence.kind] ?? 2) - (RANK[b.presence.kind] ?? 2)),
	);
</script>

<ul class="glance">
	{#each cards as { hostKey, crewmate, presence, step, face } (`${hostKey}\0${crewmate.id}`)}
		<li>
			<button
				class="card"
				class:waiting={presence.kind === "needs_you"}
				data-testid="crew-card"
				onclick={() => void crewNav.openChat(hostKey, crewmate.id)}
			>
				<CrewmateFace seed={crewmate.id} look={crewmate.look} state={face.state} size={72} ack={face.ack} />
				<span class="name">{crewmate.name}</span>
				<span class="doing"><PresenceChip {presence} {step} quietIdle={false} /></span>
			</button>
		</li>
	{/each}
</ul>

<style>
	.glance {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 12px;
		width: 100%;
		max-width: 720px;
		margin: 8px 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
	}
	.card {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		width: 160px;
		padding: 16px 10px 12px;
		border: 1px solid var(--ca-outline-subtle);
		border-radius: 14px;
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		font: inherit;
		cursor: pointer;
	}
	.card:hover {
		border-color: color-mix(in oklab, var(--ca-brand-main) 55%, var(--ca-outline-subtle));
	}
	.card:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.card.waiting {
		border-color: color-mix(in oklab, var(--ca-semantic-error, #ef4444) 55%, var(--ca-outline-subtle));
	}
	.name {
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 14px;
		font-weight: 600;
	}
	.doing {
		display: flex;
		justify-content: center;
		max-width: 100%;
		min-height: 20px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
