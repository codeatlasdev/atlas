<script lang="ts">
	/**
	 * SidebarFooter — the foot of the Crew sidebar, in the order of the projects one: the crew server pill, the crew's
	 * "New crewmate" tile beside it and Settings at the bottom (`SideFooter`). With no crew server the pill is the "Add a crew server" call to action (it
	 * opens the setup at the connect step); otherwise it opens a menu. The pill names the server, or counts them ("2
	 * servers", one dot that is green only when all answer). The menu: the servers (each opens its own settings page;
	 * an unreachable one keeps Retry) and Add a crew server; then the actions (one New group, which asks the server when
	 * there are several, and Pause all); then integrations, what's new, help (a dot on the pill and the item says there
	 * is news after an update). The menu is the kit's, so it takes focus, the arrows and Escape like every other.
	 */
	import { untrack } from "svelte";
	import {
		Settings,
		CircleHelp,
		Plug2,
		Pause,
		Play,
		Plus,
		RotateCw,
		FolderPlus,
		Sparkles,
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
	import SideFooter from "#lib/shell/side/SideFooter.svelte";
	import AddTile from "#lib/shell/side/AddTile.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		onintegrations,
		onsettings,
		onhelp,
	}: { onintegrations: () => void; onsettings: (hostKey: string) => void; onhelp: () => void } = $props();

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
	/** One dot for the pill: green only when every crew server answers. */
	const allOnline = $derived(remoteServers.every((h) => crew.connOf(h) === "ok"));
	const several = $derived(remoteServers.length > 1);
	/** What the pill says: the server's name, or how many there are. */
	const pillText = $derived(
		several
			? m.crew_workspace_sidebar_footer_servers_count({ count: remoteServers.length })
			: (remoteServers[0]?.name ?? ""),
	);
	/** What the kill switch acts on now: the servers this person may pause or resume, not every one that answers. */
	const sw = $derived(pauseSwitch());
	const switchCount = $derived(sw.targets.length);
	const canNewGroup = $derived(remoteServers.some((h) => crew.connOf(h) === "ok"));

	/** With no server and nothing else on screen the empty chat offers "Add a crew server" itself: not twice. */
	const centreOffers = $derived(
		crewView.value === "chat" && !crewNav.panel && !crew.selectedCrewmate && crew.settled,
	);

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
</script>

<SideFooter>
	<div class="server-row">
		<LazyOpen when={answering !== ""} load={() => import("#lib/crew/plan/FooterPlan.svelte")} />
		<div class="footer-pill-wrap">
			{#if remoteServers.length === 0 && !centreOffers}
				<button
					class="footer-pill footer-pill--launch"
					onclick={() => crewOnboarding.openAt("connect")}
					aria-label={m.crew_workspace_sidebar_footer_add_a_crew_server()}
				>
					<CrewFlag size={13} />
					<span>{m.crew_workspace_sidebar_footer_add_a_crew_server()}</span>
				</button>
			{:else if remoteServers.length > 0}
				<DropdownMenu side="top" align="start">
					{#snippet triggerChild(props)}
						<button {...props} class="footer-pill" aria-label={pillText}>
							<CrewFlag size={13} />
							<span class="server-dot" class:online={allOnline} aria-hidden="true"></span>
							<span class="footer-server-name">{pillText}</span>
							{#if paused}<span class="paused-tag">{m.crew_workspace_sidebar_footer_paused()}</span>{/if}
							{#if whatsNew.unseen}<span class="news-dot" aria-hidden="true"></span>{/if}
						</button>
					{/snippet}
					<DropdownMenuLabel>{m.crew_workspace_sidebar_footer_servers()}</DropdownMenuLabel>
					{#each remoteServers as h (h.key)}
						<DropdownMenuItem onclick={() => onsettings(h.key)}>
							{#snippet icon()}
								<span class="server-dot" class:online={crew.connOf(h) === "ok"} aria-hidden="true"></span>
							{/snippet}
							{crewServerLabel(h.name)}
							<span class="integration-status">{statusText(h)}</span>
						</DropdownMenuItem>
						{#if crew.connOf(h) === "unreachable"}
							<DropdownMenuItem onclick={() => void crew.retryServer(h.key)}>
								{#snippet icon()}<RotateCw size={13} />{/snippet}
								{m.common_action_retry()}
							</DropdownMenuItem>
						{/if}
					{/each}
					<DropdownMenuItem onclick={() => crewOnboarding.openAt("connect")}>
						{#snippet icon()}<Plus size={13} />{/snippet}
						{m.crew_workspace_sidebar_footer_add_a_crew_server()}
					</DropdownMenuItem>
					<DropdownMenuSeparator />
					{#if !several}
						<DropdownMenuItem onclick={() => onsettings(remoteServers[0].key)}>
							{#snippet icon()}<Settings size={13} />{/snippet}
							{m.crew_workspace_sidebar_footer_crew_server_settings()}
						</DropdownMenuItem>
					{/if}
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
					<DropdownMenuItem onclick={onintegrations}>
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
					<DropdownMenuItem onclick={onhelp}>
						{#snippet icon()}<CircleHelp size={13} />{/snippet}
						{m.crew_workspace_sidebar_footer_help()}
					</DropdownMenuItem>
				</DropdownMenu>
			{/if}
		</div>
		<!-- With a crew server the tile is where the projects sidebar has its own "add". -->
		{#if remoteServers.length > 0 || crew.activeCrewmates.length > 0}
			<AddTile
				label={recruit.creating
					? m.crew_workspace_sidebar_header_recruit_open()
					: m.crew_workspace_sidebar_header_new_crewmate()}
				aria-disabled={recruit.creating}
				onclick={() => {
					if (!recruit.creating) void recruit.start();
				}}
			/>
		{/if}
	</div>
</SideFooter>
<!-- The page of What's new in the Crew: its code is fetched the first time the item is opened. -->
<LazyOpen when={whatsNew.pageOpen} load={() => import("#lib/crew/CrewNews.svelte")} />

<style>
	.server-row {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 4px;
	}
	.footer-pill-wrap {
		flex: 1;
		min-width: 0;
		position: relative;
	}
	.footer-pill {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 6px 10px;
		border-radius: 999px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-secondary);
		font-size: 12px;
		font-weight: 500;
		cursor: default;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		transition: background 120ms;
	}
	.footer-pill:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.footer-pill--launch {
		background: var(--ca-brand-main);
		color: var(--ca-surface-base);
		height: 40px;
		font-weight: 600;
		border-color: transparent;
	}
	.footer-pill--launch:hover {
		opacity: 0.88;
		color: var(--ca-surface-base);
		background: var(--ca-brand-main);
	}
	.footer-server-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.paused-tag {
		flex: none;
		margin-left: auto;
		font-size: 10px;
		font-weight: 600;
		color: var(--ca-semantic-warning, #e8a33d);
	}
	.server-dot {
		flex: none;
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ca-semantic-warning, #e8a33d);
	}
	.server-dot.online {
		background: var(--ca-semantic-success, #2f9e44);
	}
	.news-dot {
		flex: none;
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-brand-main);
		margin-left: auto;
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
		color: var(--ca-semantic-success, #2f9e44);
	}
</style>
