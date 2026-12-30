<script lang="ts">
	/**
	 * Computers and servers: the one place for everything that runs Atlas for this person: this computer with the agents
	 * running on it, and each server with who lives there. What is done to all of them at once (a new group, pausing,
	 * integrations, what is new, help) is in the page's "…".
	 */
	import { onMount, untrack } from "svelte";
	import { hostCall } from "#lib/host.ts";
	import {
		Laptop,
		Server,
		Ellipsis,
		Settings,
		CircleHelp,
		Plug2,
		Pause,
		Play,
		Plus,
		RotateCw,
		FolderPlus,
		Sparkles,
		Columns3,
		Network,
	} from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { connectedIntegrationIds } from "#lib/crew/integrations.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { pauseSwitch, togglePauseAll } from "#lib/crew/workspace/actions.svelte.ts";
	import { readRole } from "#lib/crew/people/people.svelte.ts";
	import { newGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { whatsNew } from "#lib/crew/whatsNew.svelte.ts";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { openAgents, showAgent } from "#lib/stores/openAgents.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { Button } from "@codeatlasdev/ui";
	import { showView } from "#lib/crew/crewViews.ts";
	import { place } from "#lib/place/place.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import ComputersSettings from "#lib/components/ComputersSettings.svelte";
	import { rename } from "#lib/computers/actions.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	const open = (hostKey: string) => crewNav.openSettings({ hostKey });

	const remoteServers = $derived(crew.servers.filter((h) => h.key !== ""));
	// The connected count reads the GitHub status of each crew server, which is 0 until it is loaded. `loadServers` reads
	// store state: untracked, a failing server would re-run this effect and be asked again in a loop.
	const crewKeys = $derived(remoteServers.map((h) => h.key).filter((k) => k !== ""));
	$effect(() => {
		const keys = crewKeys;
		untrack(() => void githubCrew.loadServers(keys));
	});
	// Pause all leaves out the servers this person's role may not pause, and the role is read from the server: read it for
	// every one that answers, not only for the one whose page was opened (until then the menu would offer a pause hostd refuses).
	const answering = $derived(
		remoteServers
			.filter((h) => crew.connOf(h) === "ok")
			.map((h) => h.key)
			.join("\n"),
	);
	$effect(() => {
		const keys = answering === "" ? [] : answering.split("\n");
		untrack(() => keys.forEach((k) => void readRole(k)));
	});
	const connectedCount = $derived(connectedIntegrationIds(githubCrew.connected).size);
	/** Every server that can be paused (this computer's too): a pause on any of them is the kill switch's state. */
	const paused = $derived(crew.anyPaused);
	const several = $derived(remoteServers.length > 1);
	/** What the kill switch acts on now: the servers this person may pause or resume, not every one that answers. */
	const sw = $derived(pauseSwitch());
	const switchCount = $derived(sw.targets.length);
	const canNewGroup = $derived(remoteServers.some((h) => crew.connOf(h) === "ok"));

	const statusText = (h: (typeof remoteServers)[number]) => {
		const c = crew.connOf(h);
		return c === "ok"
			? m.crew_workspace_sidebar_footer_server_online()
			: c === "updating"
				? m.crew_workspace_sidebar_footer_server_updating()
				: c === "unreachable"
					? m.crew_workspace_sidebar_footer_server_unreachable()
					: m.crew_workspace_sidebar_footer_server_connecting();
	};

	/** A server that lists a crewmate twice still shows it once. */
	const oneEach = <T extends { id: string }>(list: T[]) => dedupeBy(list, (c) => c.id);
	/** What the computer calls itself. */
	let computer = $state("");
	onMount(() => {
		void hostCall<{ hostname: string }>("info")
			.then((r) => (computer = r.hostname.replace(/\.local$/, "")))
			.catch(() => {});
	});
	/** The agents of this computer: the ones of another are under it, never shown as if they ran here. */
	const agents = $derived(openAgents().filter((a) => !computers.elsewhere(ws.worktree(a.at)?.computer)));
	const mine = $derived(computers.list.find((c) => c.here));
	let section = $state<HTMLElement>();
	/** The menu gives the focus back to its button as it closes: the field takes it after that. */
	function addComputer() {
		setTimeout(() => {
			const field = section?.querySelector<HTMLInputElement>("[data-add] input");
			field?.scrollIntoView({ block: "center" });
			field?.focus();
		}, 0);
	}
	const running = $derived(agents.filter((a) => a.state === "working"));
	const version = $derived(updates.info?.app.version ?? "");
	const local = $derived(oneEach(crew.servers.find((h) => h.key === "")?.crewmates ?? []));
</script>

<section class="computers" aria-labelledby="computers-title" bind:this={section}>
	<ViewHeader>
		{#snippet start()}
			<ShowSidebar />
			<h2 id="computers-title">{m.place_computers_title()}</h2>
		{/snippet}
		{#snippet end()}
			<DropdownMenu align="end">
				{#snippet triggerChild(props)}
					<button {...props} class="more" aria-label={m.place_computers_more()}>
						<Ellipsis size={16} aria-hidden="true" />
						{#if whatsNew.unseen}<span class="news-dot" aria-hidden="true"></span>{/if}
					</button>
				{/snippet}
				{#if canNewGroup}
					<DropdownMenuItem onclick={() => void newGroup()}>
						{#snippet icon()}<FolderPlus size={13} />{/snippet}
						{m.crew_workspace_sidebar_new_group_ellipsis()}
					</DropdownMenuItem>
				{/if}
				<DropdownMenuItem disabled={switchCount === 0} onclick={() => void togglePauseAll()}>
					{#snippet icon()}
						{#if paused}<Play size={13} />{:else}<Pause size={13} />{/if}
					{/snippet}
					{#if several}
						{paused
							? m.crew_workspace_sidebar_footer_resume_all_servers({ count: switchCount })
							: m.crew_workspace_sidebar_footer_pause_all_servers({ count: switchCount })}
					{:else}
						{paused
							? m.crew_workspace_sidebar_footer_resume_all()
							: m.crew_workspace_sidebar_footer_pause_all()}
					{/if}
					{#if switchCount === 0}
						<span class="integration-status">{m.crew_workspace_sidebar_footer_pause_owner_only()}</span>
					{/if}
				</DropdownMenuItem>
				<DropdownMenuSeparator />
				<DropdownMenuItem onclick={() => showView("board")}>
					{#snippet icon()}<Columns3 size={13} />{/snippet}
					{m.crew_workspace_view_bar_board()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => showView("organization")}>
					{#snippet icon()}<Network size={13} />{/snippet}
					{m.crew_org_title()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => (place.catalog = { detail: null })}>
					{#snippet icon()}<Plug2 size={13} />{/snippet}
					{m.crew_workspace_integrations_catalog_integrations()}
					<span class="integration-status" class:integration-status--on={connectedCount > 0}>
						{connectedCount > 0
							? m.crew_workspace_integrations_connected_count({ count: connectedCount })
							: m.crew_workspace_sidebar_footer_manage()}
					</span>
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => whatsNew.open()}>
					{#snippet icon()}<Sparkles size={13} />{/snippet}
					{m.crew_workspace_sidebar_footer_whats_new()}
					{#if whatsNew.unseen}<span class="news-dot news-dot--item" aria-hidden="true"></span>{/if}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => crewOnboarding.openAt("intro")}>
					{#snippet icon()}<CircleHelp size={13} />{/snippet}
					{m.crew_workspace_sidebar_footer_help()}
				</DropdownMenuItem>
			</DropdownMenu>
			<DropdownMenu align="end">
				{#snippet triggerChild(props)}
					<Button {...props} size="sm">
						{#snippet leading()}<Plus size={14} />{/snippet}
						{m.common_action_add()}
					</Button>
				{/snippet}
				<DropdownMenuItem onclick={addComputer}>
					{#snippet icon()}<Laptop size={13} />{/snippet}
					{m.computers_add_mine()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => crewOnboarding.openAt("connect")}>
					{#snippet icon()}<Server size={13} />{/snippet}
					{m.crew_workspace_sidebar_footer_add_a_crew_server()}
				</DropdownMenuItem>
			</DropdownMenu>
		{/snippet}
	</ViewHeader>
	<div class="body">
		<div class="column">
			<h3>{m.place_this_computer()}</h3>
			<div class="card">
				<span class="icon" aria-hidden="true"><Laptop size={20} /></span>
				<div class="facts">
					<p class="name">{mine?.name || computer || m.place_this_computer()}</p>
					<p class="detail">
						{m.place_computer_running({ count: running.length })}{#if version}{" · " +
								m.place_atlas_version({ version })}{/if}
					</p>
					{#if agents.length || local.length}
						<div class="who">
							{#each local as c (c.id)}
								<button class="chip" onclick={() => void crewNav.openChat("", c.id)}>
									<CrewmateFace seed={c.id} look={c.look} state="idle" size={20} />{c.name}
								</button>
							{/each}
							{#each agents as a (a.tab.id)}
								<button class="chip" onclick={() => showAgent(a.tab)}>
									<AgentLogo agent={a.agent} size={14} />{a.name}
								</button>
							{/each}
						</div>
					{/if}
				</div>
				{#if mine}
					<Button size="sm" variant="ghost" onclick={() => void rename(mine)}
						>{m.common_action_rename()}</Button
					>
				{/if}
				<Button size="sm" variant="ghost" onclick={() => updates.show()}>
					{m.shell_commands_settings()}
				</Button>
			</div>

			<ComputersSettings />

			{#if remoteServers.length}
				<h3>{m.crew_workspace_sidebar_footer_servers()}</h3>
				{#each remoteServers as h (h.key)}
					{@const label = crewServerLabel(h.name)}
					<div class="card" data-server={h.key}>
						<span class="icon" aria-hidden="true"><Server size={20} /></span>
						<div class="facts">
							<p class="name">
								{label}
								<span class="state" class:online={crew.connOf(h) === "ok"}>{statusText(h)}</span>
								{#if h.paused}<span class="state">{m.crew_workspace_sidebar_footer_paused()}</span>{/if}
							</p>
							<p class="detail">
								{m.place_server_lives({ count: h.crewmates.length })}{#if h.version}{" · " +
										m.place_atlas_version({ version: h.version })}{/if}
							</p>
							{#if h.crewmates.length}
								<div class="who">
									{#each oneEach(h.crewmates) as c (c.id)}
										<button class="chip" onclick={() => void crewNav.openChat(h.key, c.id)}>
											<CrewmateFace seed={c.id} look={c.look} state="idle" size={20} />{c.name}
										</button>
									{/each}
								</div>
							{/if}
						</div>
						{#if crew.connOf(h) === "unreachable"}
							<Button size="sm" variant="ghost" onclick={() => void crew.retryServer(h.key)}>
								{#snippet leading()}<RotateCw size={13} />{/snippet}
								{m.common_action_retry()}
							</Button>
						{/if}
						<Button size="sm" variant="outlined" onclick={() => open(h.key)}>
							{m.common_action_open()}
						</Button>
					</div>
				{/each}
				<LazyOpen when={answering !== ""} load={() => import("#lib/crew/plan/FooterPlan.svelte")} />
			{/if}
		</div>
	</div>
</section>
<!-- The page of What's new in the Crew: its code is fetched the first time the item is opened. -->
<LazyOpen when={whatsNew.pageOpen} load={() => import("#lib/crew/CrewNews.svelte")} />

<style>
	.computers {
		flex: 1;
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	.body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 16px 24px 32px;
	}
	.column {
		display: flex;
		flex-direction: column;
		gap: 8px;
		max-width: 848px;
		margin-inline: auto;
	}
	h3 {
		margin: 12px 0 0;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	.card {
		display: flex;
		align-items: center;
		gap: 14px;
		padding: 14px 16px;
		border-radius: 12px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.icon {
		display: grid;
		place-items: center;
		flex: none;
		width: 40px;
		height: 40px;
		border-radius: 10px;
		background: var(--ca-vibrancy-fill);
	}
	.facts {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	p {
		margin: 0;
	}
	.name {
		display: flex;
		align-items: center;
		gap: 8px;
		font-weight: 650;
	}
	.state {
		font-size: 11px;
		font-weight: 600;
		color: var(--ca-semantic-warning);
	}
	.state.online {
		color: var(--ca-semantic-success);
	}
	.detail {
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.who {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-inline-start: -6px;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		max-width: 220px;
		padding: 2px 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	/* The face is drawn low in its box: up, so it centres on the name. */
	.chip :global(svg) {
		translate: 0 -1.5px;
	}
	.chip:hover {
		background: var(--ca-action-hover);
	}
	.more {
		position: relative;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 28px;
		height: 28px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.more:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.news-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-brand-main);
	}
	.more .news-dot {
		position: absolute;
		top: 3px;
		right: 3px;
	}
	.news-dot--item {
		margin-left: 8px;
	}
	.integration-status {
		margin-left: auto;
		padding-left: 8px;
		white-space: nowrap;
		font-size: 11px;
		color: var(--ca-text-disabled);
	}
	.integration-status--on {
		color: var(--ca-semantic-success);
	}
</style>
