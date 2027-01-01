<script lang="ts">
	/**
	 * The one "+" of the open project: everything that can be added to it. A section's own "+" (shown with the pointer or
	 * the keyboard on that section) is this menu narrowed to its kind.
	 */
	import { DropdownMenu, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import {
		Bot,
		FolderPlus,
		GitBranchPlus,
		Hash,
		MessageSquarePlus,
		Plus,
		Server,
		SquareTerminal,
		UserPlus,
		Users,
	} from "@lucide/svelte";
	import { channels } from "#lib/channels/channels.svelte.ts";
	import { folders } from "#lib/folders/folders.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { runCommand } from "#lib/keymap.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { ProjectView } from "#lib/api.ts";

	let {
		project,
		kind = "all",
		worded = false,
	}: {
		project: ProjectView;
		kind?: "all" | "crewmate" | "work" | "person";
		/** With its word: a "+" with nothing beside it does not say what it adds to. */
		worded?: boolean;
	} = $props();

	const label = $derived(
		kind === "crewmate"
			? m.crew_workspace_sidebar_header_new_crewmate()
			: kind === "person"
				? m.place_add_person()
				: m.place_add(),
	);

	/** Terminals and chats are the workbench's: it comes on screen, in this project, before the command runs. */
	function start(command: string) {
		ws.view = "worktree";
		if (ws.selected?.repoId !== project.id) {
			store.selected = project.id;
			ws.select(project.id);
		}
		runCommand(command);
	}
	async function crewmate() {
		const { recruit } = await import("#lib/crew/workspace/actions.svelte.ts");
		await recruit.start({ project: { name: project.name, path: project.root } });
	}
	async function computer() {
		const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
		crewOnboarding.openAt("connect");
	}
	/**
	 * A person is invited to this project where its crew is on a server (the invite opens on it, over the People page); with
	 * no group for it, to a server; with no server, adding one comes first.
	 */
	async function person() {
		const [{ crew }, { crewNav }, { crewOf }, { inviteFor }] = await Promise.all([
			import("#lib/stores/crew.svelte.ts"),
			import("#lib/crew/workspace/navigate.svelte.ts"),
			import("#lib/place/origins.svelte.ts"),
			import("#lib/crew/invite/inviteFor.svelte.ts"),
		]);
		const group = crewOf(project).groups.find((g) => g.hostKey !== "");
		if (group) {
			inviteFor.at = group;
			crewNav.openSettings({ hostKey: group.hostKey, section: "people" });
		} else if (crew.servers.some((h) => h.key !== "")) crewNav.openSettings({ section: "people" });
		else await computer();
	}
</script>

{#if kind === "crewmate" || kind === "person"}
	<button class="plus" aria-label={label} onclick={() => void (kind === "crewmate" ? crewmate() : person())}>
		<Plus size={13} />
	</button>
{:else}
	<DropdownMenu align="start">
		{#snippet triggerChild(props)}
			<button {...props} class="plus" class:main={kind === "all"} class:worded aria-label={label}>
				<Plus size={13} />
				{#if worded}{m.common_action_add()}{/if}
			</button>
		{/snippet}
		{#if kind === "all"}
			<DropdownMenuItem onclick={() => void crewmate()}>
				{#snippet icon()}<UserPlus size={13} />{/snippet}
				{m.crew_workspace_sidebar_header_new_crewmate()}
			</DropdownMenuItem>
			<DropdownMenuSeparator />
		{/if}
		<DropdownMenuItem onclick={() => start("atlas::NewAgentSession")}>
			{#snippet icon()}<Bot size={13} />{/snippet}
			{m.shell_commands_new_agent_session()}
		</DropdownMenuItem>
		<!-- A chat runs on this computer: a project over SSH has none to offer. -->
		{#if !project.host}
			<DropdownMenuItem onclick={() => start("atlas::NewAgentChat")}>
				{#snippet icon()}<MessageSquarePlus size={13} />{/snippet}
				{m.project_chat_new()}
			</DropdownMenuItem>
		{/if}
		<DropdownMenuItem onclick={() => start("workspace::NewTerminal")}>
			{#snippet icon()}<SquareTerminal size={13} />{/snippet}
			{m.shell_commands_new_terminal()}
		</DropdownMenuItem>
		{#if project.kind !== "folder"}
			<DropdownMenuItem onclick={() => (worktrees.newDialog = { open: true, repoId: project.id })}>
				{#snippet icon()}<GitBranchPlus size={13} />{/snippet}
				{m.shell_commands_new_worktree()}
			</DropdownMenuItem>
		{/if}
		{#if !project.host && channels.supported}
			<DropdownMenuItem onclick={() => channels.create(project.root)}>
				{#snippet icon()}<Hash size={13} />{/snippet}
				{m.channels_new()}
			</DropdownMenuItem>
		{/if}
		{#if !project.host && folders.supported}
			<DropdownMenuItem onclick={() => void folders.create(project.root)}>
				{#snippet icon()}<FolderPlus size={13} />{/snippet}
				{m.folders_new()}
			</DropdownMenuItem>
		{/if}
		{#if kind === "all"}
			<DropdownMenuSeparator />
			<DropdownMenuItem onclick={() => void computer()}>
				{#snippet icon()}<Server size={13} />{/snippet}
				{m.crew_workspace_sidebar_footer_add_a_crew_server()}
			</DropdownMenuItem>
			<DropdownMenuItem onclick={() => void person()}>
				{#snippet icon()}<Users size={13} />{/snippet}
				{m.place_add_person()}
			</DropdownMenuItem>
		{/if}
	</DropdownMenu>
{/if}

<style>
	.plus {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 20px;
		height: 20px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.plus.main {
		width: 22px;
		height: 22px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.plus.worded {
		width: auto;
		height: 26px;
		gap: 5px;
		padding: 0 9px 0 7px;
		font: inherit;
		font-size: 12.5px;
	}
	.plus:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
