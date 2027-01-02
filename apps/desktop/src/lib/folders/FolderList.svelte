<script lang="ts">
	/** The folders of the open project, each with the chats and crewmates a person put in it. */
	import { Ellipsis } from "@lucide/svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { twinNames } from "#lib/components/sidebar/work.ts";
	import CrewmateListRow from "#lib/crew/CrewmateListRow.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { heldBy } from "#lib/shell/side/held.ts";
	import { insideOf } from "#lib/shell/side/inside.ts";
	import type { OpenRow } from "#lib/stores/openAgents.ts";
	import { chats as known } from "#lib/sessions/chats.svelte.ts";
	import Entries from "#lib/sessions/Entries.svelte";
	import { entriesOf } from "#lib/sessions/rows.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { dragItem, dropItem } from "./drag.ts";
	import FolderMenu from "./FolderMenu.svelte";
	import FolderRow from "./FolderRow.svelte";
	import { chatItem, crewItem, folders, type Folder } from "./folders.svelte.ts";

	let { root, rows, filter = "" }: { root: string; rows: OpenRow[]; filter?: string } = $props();

	const needle = $derived(filter.trim().toLocaleLowerCase());
	const twins = $derived(twinNames(rows));
	/** What a folder shows: its chats, open or closed (a pinned one is above), and its crewmates that are there. */
	function inside(f: Folder) {
		const listed = f.items.filter((i) => !folders.isPinned(root, i));
		const chats = entriesOf(listed, rows, (c) => known.of(c)).filter(
			(e) => !needle || "open" in e || (e.closed.title ?? "").toLocaleLowerCase().includes(needle),
		);
		const mates = crew.activeCrewmates.filter(
			(e) =>
				f.items.includes(crewItem(e.hostKey, e.crewmate.id)) &&
				(!needle || e.crewmate.name.toLocaleLowerCase().includes(needle)),
		);
		return { chats, mates };
	}
	const shown = $derived(
		folders
			.of(root)
			.map((f) => ({ f, ...inside(f) }))
			.filter(
				(x) => !needle || x.chats.length || x.mates.length || x.f.name.toLocaleLowerCase().includes(needle),
			),
	);
	let over = $state<string | null>(null);
	const held = (chats: ReturnType<typeof inside>["chats"], mates: ReturnType<typeof inside>["mates"]) =>
		heldBy([...chats.map(insideOf.entry), ...mates.map((e) => insideOf.crewmate(e.hostKey, e.crewmate, on))]);

	const onPage = $derived(ws.view === "crew" && crewView.value === "chat" && crewNav.panel === null);
	const on = (hostKey: string, id: string) =>
		onPage && crew.selected?.hostKey === hostKey && crew.selected.crewmateId === id;
</script>

{#each shown as { f, chats, mates } (f.id)}
	{@const open = !f.collapsed || !!needle}
	<div
		class="group"
		class:over={over === f.id}
		role="group"
		aria-label={f.name}
		{...dropItem(
			(item) => void folders.put(root, item, f.id),
			(is) => (over = is ? f.id : over === f.id ? null : over),
		)}
	>
		<FolderRow
			name={f.name}
			color={f.color}
			icon={f.icon}
			{open}
			count={chats.length + mates.length}
			held={open ? undefined : held(chats, mates)}
			ontoggle={() => void folders.toggle(root, f)}
		>
			{#snippet menu()}
				<RowMore label={m.folders_menu({ name: f.name })} class="hover-btn">
					{#snippet icon()}<Ellipsis size={13} />{/snippet}
					<FolderMenu {root} folder={f} />
				</RowMore>
			{/snippet}
		</FolderRow>
		{#if open}
			<div class="inside">
				<Entries entries={chats} {twins} {root} />
				<div class="mates">
					{#each mates as { hostKey, crewmate } (crewItem(hostKey, crewmate.id))}
						<div role="presentation" draggable="true" ondragstart={dragItem(crewItem(hostKey, crewmate.id))}>
							<CrewmateListRow
								{hostKey}
								{crewmate}
								compact
								{root}
								active={on(hostKey, crewmate.id)}
								unread={crew.hasUnread(hostKey, crewmate.id)}
								onclick={() => void crewNav.openChat(hostKey, crewmate.id)}
							/>
						</div>
					{/each}
				</div>
				{#if !chats.length && !mates.length && !needle}
					<p class="empty">{m.folders_empty()}</p>
				{/if}
			</div>
		{/if}
	</div>
{/each}

<style>
	.group {
		display: flex;
		flex: none;
		flex-direction: column;
		gap: 1px;
		border-radius: 8px;
	}
	.group.over {
		background: color-mix(in oklab, var(--ca-brand-main) 12%, transparent);
	}
	.inside {
		display: flex;
		flex-direction: column;
		gap: 1px;
		margin-left: 14px;
	}
	.mates {
		display: flex;
		flex-direction: column;
		/* A crewmate's face stands under the chats' marks: its row brings a gutter of its own. */
		margin-left: -10px;
		--side-gutter: 30px;
		--side-hit: 12px;
		--face-pad: 4px;
	}
	.empty {
		margin: 0;
		padding: 2px 8px 4px 22px;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-secondary);
	}
</style>
