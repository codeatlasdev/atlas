<script lang="ts">
	/**
	 * WorkspaceEmpty — the right panel when no crewmate is selected: the crew itself (`CrewGlance`) and the recruit
	 * button; with no crewmate, no server or nothing read yet, a calm horizon that says which.
	 */
	import CrewGlance from "#lib/crew/workspace/CrewGlance.svelte";
	import ServerStatus from "#lib/crew/workspace/ServerStatus.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	// A crewmate lives on a crew server: with none, Recruit could only open the setup, so the panel says what is missing
	// and its one button adds a server.
	const hasServer = $derived(crew.servers.some((h) => isCrewServerKey(h.key)));
	const crewed = $derived(crew.settled && hasServer && crew.activeCrewmates.length > 0);
	/** Servers with nobody to show that did not answer: without them "nobody on your crew" would be a guess. */
	const silent = $derived(
		crew.servers.filter((h) => isCrewServerKey(h.key) && !h.ok && h.crewmates.length === 0),
	);
</script>

<div class="panel-empty" class:crewed>
	{#if !crewed}
		<svg
			class="horizon-art"
			width="120"
			height="64"
			viewBox="0 0 120 64"
			fill="none"
			xmlns="http://www.w3.org/2000/svg"
			aria-hidden="true"
		>
			<path
				d="M0 46 Q30 42 60 46 Q90 50 120 46"
				stroke="currentColor"
				stroke-width="1"
				opacity="0.2"
				fill="none"
			/>
			<path
				d="M0 52 Q30 48 60 52 Q90 56 120 52"
				stroke="currentColor"
				stroke-width="1"
				opacity="0.12"
				fill="none"
			/>
			<line x1="0" y1="44" x2="120" y2="44" stroke="currentColor" stroke-width="1.5" opacity="0.28" />
			<g transform="translate(46, 8)">
				<line x1="14" y1="8" x2="14" y2="36" stroke="currentColor" stroke-width="1.5" opacity="0.38" />
				<path d="M14 10 L24 28 L14 28 Z" fill="currentColor" opacity="0.28" />
				<path d="M2 36 Q14 40 26 36 L24 34 L4 34 Z" fill="currentColor" opacity="0.32" />
			</g>
		</svg>
	{/if}
	{#if !crew.settled}
		<!-- The first read of the crew servers has not answered: it is not known yet whether there is a crew to choose from. -->
		<p class="empty-calm" role="status" aria-busy="true">{m.crew_workspace_empty_connecting()}</p>
	{:else if !hasServer}
		<p class="empty-calm">{m.crew_workspace_empty_no_server()}</p>
		<button class="btn-primary-pill" onclick={() => crewOnboarding.openAt("connect")}>
			{m.crew_workspace_sidebar_footer_add_a_crew_server()}
		</button>
	{:else}
		{#if crewed}
			<p class="empty-calm">{m.crew_workspace_empty_choose_or_recruit_another()}</p>
			<CrewGlance />
		{:else if silent.length === 0}
			<p class="empty-calm">{m.crew_workspace_empty_nobody()}</p>
		{/if}
		{#each silent as server (server.key)}
			<ServerStatus {server} />
		{/each}
		<button class="btn-primary-pill" onclick={() => void recruit.start()} disabled={recruit.creating}>
			{m.crew_workspace_empty_recruit_a_crewmate()}
		</button>
	{/if}
</div>

<style>
	.panel-empty {
		flex: 1;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 8px;
		padding: 32px;
		text-align: center;
		min-height: 0;
		overflow-y: auto;
	}
	/* A crew taller than the panel scrolls from its top instead of being cut at both ends. */
	.panel-empty.crewed {
		justify-content: safe center;
	}
	/* A full panel scrolls; nothing in it is squeezed to make room. */
	.panel-empty > :global(*) {
		flex-shrink: 0;
	}
	.btn-primary-pill {
		margin-top: 8px;
		height: 48px;
		padding: 0 24px;
		border-radius: 999px;
		border: none;
		background: var(--ca-brand-main);
		color: var(--ca-surface-base);
		font-size: 13px;
		font-weight: 500;
		cursor: default;
	}
	.btn-primary-pill:hover {
		opacity: 0.85;
	}
	.btn-primary-pill:disabled {
		opacity: 0.4;
	}

	/* Horizon empty state art */
	.horizon-art {
		color: var(--ca-text-secondary);
		margin-bottom: 4px;
	}
	.empty-calm {
		font-size: 14px;
		font-weight: 500;
		color: var(--ca-text-primary);
		margin: 0;
	}
</style>
