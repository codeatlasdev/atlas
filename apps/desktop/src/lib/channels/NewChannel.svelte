<script lang="ts">
	/** A channel's name and who is in it, picked by face: a new one, or one that is there already. */
	import { Button, Dialog, TextField } from "@codeatlasdev/ui";
	import { Check } from "@lucide/svelte";
	import { SvelteSet } from "svelte/reactivity";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { chatItem, crewItem } from "#lib/folders/folders.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crewOf, loadOrigins } from "#lib/place/origins.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { openAgents } from "#lib/stores/openAgents.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { channels } from "./channels.svelte.ts";
	import Face from "./Face.svelte";

	const ask = $derived(channels.creating);
	let name = $state("");
	const picked = new SvelteSet<string>();
	let busy = $state(false);

	$effect(() => {
		if (!ask) return;
		name = ask.name;
		picked.clear();
		for (const item of ask.items) picked.add(item);
	});

	$effect(() => {
		if (ask) loadOrigins(store.projects);
	});

	const project = $derived(store.projects.find((p) => p.root === ask?.project));
	/** Who is in it already, the chats open in the project, then its crewmates. */
	const choices = $derived.by(() => {
		if (!project) return [];
		const chats = openAgents().flatMap((a) =>
			a.repoId === project.id && a.tab.conversation
				? [{ item: chatItem(a.tab.conversation), name: a.name, agent: a.agent }]
				: [],
		);
		const here = new Set(crewOf(project).crewmates.map((x) => `${x.hostKey}/${x.id}`));
		const mates = crew.activeCrewmates
			.filter((e) => here.has(`${e.hostKey}/${e.crewmate.id}`))
			.map((e) => ({
				item: crewItem(e.hostKey, e.crewmate.id),
				name: e.crewmate.name,
				agent: e.crewmate.agent,
			}));
		return dedupeBy([...(ask?.members ?? []), ...chats, ...mates], (x) => x.item);
	});
	const chosen = $derived(choices.filter((x) => picked.has(x.item)));
	const ready = $derived(!!name.trim() && chosen.length > 0 && chosen.length <= 8 && !busy);

	const close = () => (channels.creating = null);

	async function make() {
		if (!ask || !ready) return;
		busy = true;
		const members = chosen.map((x) => x.item);
		const made = ask.id
			? await channels.change(ask.project, ask.id, name, members)
			: await channels.make(ask.project, name, members);
		busy = false;
		if (made) close();
	}
</script>

<Dialog
	open={!!ask}
	onOpenChange={(o) => !o && close()}
	title={ask?.id ? m.channels_edit_title({ name: ask.name }) : m.channels_new_title()}
	size="sm"
>
	<form
		onsubmit={(e) => {
			e.preventDefault();
			void make();
		}}
	>
		<TextField bind:value={name} label={m.channels_name()} autocomplete="off" />
		{#if choices.length}
			<div class="who" role="group" aria-label={m.channels_who()}>
				{#each choices as x (x.item)}
					{@const on = picked.has(x.item)}
					<button
						type="button"
						aria-pressed={on}
						onclick={() => (on ? picked.delete(x.item) : picked.add(x.item))}
					>
						<Face item={x.item} agent={x.agent} size={24} />
						<span>{x.name}</span>
						{#if on}<Check size={14} aria-hidden="true" />{/if}
					</button>
				{/each}
			</div>
		{:else}
			<p class="none">{m.channels_nobody()}</p>
		{/if}
	</form>
	{#snippet actions()}
		<Button variant="ghost" onclick={close}>{m.common_action_cancel()}</Button>
		<Button variant="filled" disabled={!ready} onclick={() => void make()}
			>{ask?.id ? m.common_action_save() : m.channels_create()}</Button
		>
	{/snippet}
</Dialog>

<style>
	.who {
		display: flex;
		flex-direction: column;
		gap: 2px;
		max-height: 280px;
		margin-top: 12px;
		overflow-y: auto;
	}
	button {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 6px 10px;
		border: 0;
		border-radius: 10px;
		background: none;
		font: inherit;
		font-size: 13px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	button[aria-pressed="true"] {
		background: color-mix(in oklab, var(--ca-brand-main) 16%, transparent);
	}
	button span:nth-of-type(2) {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.none {
		margin: 12px 0 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
</style>
