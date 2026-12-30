<script lang="ts">
	/** The "…" of one crew group: pause or resume it, its instructions and secrets, its teams and mission. */
	import { Ellipsis, Pause, Play, Settings2, Users } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import type { CrewGroup } from "#lib/crew/groups.ts";
	import { handleGroupAction } from "#lib/crew/workspace/actions.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, id, name }: { hostKey: string; id: string; name: string } = $props();

	const group = $derived(crew.servers.find((h) => h.key === hostKey)?.groups?.find((g) => g.id === id));
	const any = $derived(
		crew.groupActionsOf(hostKey, id).length > 0 || crew.groupConfigOf(hostKey) || crew.orgCapOf(hostKey),
	);
	/** A dialog is mounted the first time it is asked for: its code is not loaded before. */
	let dialog = $state<"teams" | "config" | null>(null);
	let open = $state(false);
	function show(which: "teams" | "config") {
		dialog = which;
		open = true;
	}
	const dialogProps = {
		get open() {
			return open;
		},
		set open(v: boolean) {
			open = v;
		},
		get hostKey() {
			return hostKey;
		},
		get group() {
			return group as CrewGroup;
		},
	};
</script>

{#if any}
	<DropdownMenu align="end">
		{#snippet triggerChild(props)}
			<button
				{...props}
				class="group-act group-more"
				aria-label={m.crew_workspace_sidebar_group_more({ name })}
			>
				<Ellipsis size={14} aria-hidden="true" />
			</button>
		{/snippet}
		{#each crew.groupActionsOf(hostKey, id) as act (act)}
			<DropdownMenuItem onclick={() => void handleGroupAction(hostKey, id, act, name)}>
				{#snippet icon()}{#if act === "pause"}<Pause size={14} />{:else}<Play size={14} />{/if}{/snippet}
				{act === "pause"
					? m.crew_workspace_sidebar_group_pause({ name })
					: m.crew_workspace_sidebar_group_resume({ name })}
			</DropdownMenuItem>
		{/each}
		{#if crew.groupConfigOf(hostKey)}
			<DropdownMenuItem onclick={() => show("config")}>
				{#snippet icon()}<Settings2 size={14} />{/snippet}
				{m.crew_group_config_open({ name })}
			</DropdownMenuItem>
		{/if}
		{#if crew.orgCapOf(hostKey)}
			<DropdownMenuItem onclick={() => show("teams")}>
				{#snippet icon()}<Users size={14} />{/snippet}
				{m.crew_org_teams_open({ name })}
			</DropdownMenuItem>
		{/if}
	</DropdownMenu>
{/if}

{#if group && dialog === "teams"}
	<Lazy load={() => import("#lib/crew/org/TeamsDialog.svelte")} props={dialogProps} />
{:else if group && dialog === "config"}
	<Lazy load={() => import("#lib/crew/workspace/GroupConfigDialog.svelte")} props={dialogProps} />
{/if}

<style>
	.group-act {
		flex: none;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 20px;
		height: 20px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.group-act:hover,
	.group-act[aria-expanded="true"] {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
