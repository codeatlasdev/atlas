<!-- The crewmates that live on this server: face, name, what it is doing and its project. A press opens its chat. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { FolderPlus, UserPlus } from "@lucide/svelte";
	import { faceOf } from "#lib/crew/crewmateFace.ts";
	import FaceMark from "#lib/crew/FaceMark.svelte";
	import { newGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import { presenceLabel } from "#lib/crew/status/presence.ts";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { projectOfMate } from "#lib/place/origins.svelte.ts";
	import { crew, type Crewmate } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		hostKey,
		mates,
		online,
		recruits,
		groups,
	}: {
		hostKey: string;
		mates: Crewmate[];
		online: boolean;
		/** This person may add a crewmate, or a group. */
		recruits: boolean;
		groups: boolean;
	} = $props();

	const RANK: Record<string, number> = { needs_you: 0, working: 1 };
	const listed = $derived(
		[...mates].sort((a, b) => (RANK[a.state] ?? 2) - (RANK[b.state] ?? 2) || a.name.localeCompare(b.name)),
	);
	const loading = $derived(crew.servers.find((h) => h.key === hostKey)?.conn === "loading");

	/** Offline is the server's state, said once at the top, not on every face. */
	function doing(c: Crewmate): string {
		if (!online) return "";
		const { presence, step } = crewPresence(hostKey, c);
		// What it works on is in the rows above; here, that it does.
		return presenceLabel(presence, c.state === "working" ? undefined : step);
	}
</script>

<section aria-labelledby="home-crewmates">
	<header>
		<h3 id="home-crewmates">{m.crew_server_page_home_crewmates()}</h3>
		{#if groups}
			<Button size="sm" variant="ghost" disabled={!online} onclick={() => void newGroup(hostKey)}>
				{#snippet leading()}<FolderPlus size={13} aria-hidden="true" />{/snippet}
				{m.crew_workspace_sidebar_new_group_ellipsis()}
			</Button>
		{/if}
		{#if recruits}
			<Button size="sm" variant="outlined" disabled={!online} onclick={() => recruit.start({ hostKey })}>
				{#snippet leading()}<UserPlus size={13} aria-hidden="true" />{/snippet}
				{m.crew_workspace_sidebar_header_new_crewmate()}
			</Button>
		{/if}
	</header>
	{#if listed.length > 0}
		<ul>
			{#each listed as c (c.id)}
				<li>
					<button class="mate" data-state={c.state} onclick={() => void crewNav.openChat(hostKey, c.id)}>
						<FaceMark seed={c.id} look={c.look} state={faceOf(c.state)} size={32} />
						<span class="name">{c.name}</span>
						<span class="meta">{[doing(c), projectOfMate(hostKey, c.id)].filter(Boolean).join(" · ")}</span>
					</button>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="none">
			{loading ? m.crew_server_page_home_reading() : m.crew_server_page_home_no_crewmates()}
		</p>
	{/if}
</section>

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	header {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		padding: 0 2px;
	}
	h3 {
		flex: 1;
		margin: 0;
		font-size: 13px;
		font-weight: 650;
		color: var(--ca-text-primary);
	}
	ul {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(210px, 100%), 1fr));
		gap: 8px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		min-width: 0;
	}
	.mate {
		display: grid;
		grid-template-columns: 36px minmax(0, 1fr);
		column-gap: 10px;
		align-items: center;
		width: 100%;
		padding: 10px 12px;
		border-radius: 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised);
		color: inherit;
		font: inherit;
		text-align: left;
	}
	.mate:hover {
		background: var(--ca-vibrancy-fill);
	}
	.mate:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.mate[data-state="needs_you"] {
		border-color: var(--ca-semantic-warning);
	}
	.mate > :global(:first-child) {
		grid-row: span 2;
	}
	.name,
	.meta {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.name {
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.meta {
		min-height: 1.4em;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.none {
		margin: 0;
		padding: 0 2px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
</style>
