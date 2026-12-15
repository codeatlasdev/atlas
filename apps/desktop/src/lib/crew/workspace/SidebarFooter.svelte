<script lang="ts">
	/**
	 * SidebarFooter — the crew server pill. With no crew server the pill is the "Add a crew server" call to action (it
	 * opens the setup at the connect step); otherwise it opens a menu (integrations, every crew server with its own
	 * status, pause all, settings, what's new, help; a dot on the pill and the item says there is news after an update). The menu is the kit's, so it takes focus, the arrows and Escape like every other.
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
	import { togglePauseAll } from "#lib/crew/workspace/actions.svelte.ts";
	import { newGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { whatsNew } from "#lib/crew/whatsNew.svelte.ts";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		onintegrations,
		onsettings,
		onhelp,
	}: { onintegrations: () => void; onsettings: () => void; onhelp: () => void } = $props();

	const remoteServers = $derived(crew.servers.filter((h) => h.key !== ""));
	// The connected count reads the GitHub status of each crew server, which is 0 until it is loaded. `loadServers` reads
	// store state: untracked, a failing server would re-run this effect and be asked again in a loop.
	const crewKeys = $derived(remoteServers.map((h) => h.key).filter((k) => k.startsWith("ssh:")));
	$effect(() => {
		const keys = crewKeys;
		untrack(() => void githubCrew.loadServers(keys));
	});
	const connectedCount = $derived(connectedIntegrationIds(githubCrew.connected).size);
	/** Every server that can be paused (this computer's too): a pause on any of them is the kill switch's state. */
	const paused = $derived(crew.anyPaused);
	/** One dot for the pill: green only when every crew server answers. */
	const allOnline = $derived(remoteServers.every((h) => crew.connOf(h) === "ok"));

	const statusText = (h: (typeof remoteServers)[number]) => {
		const c = crew.connOf(h);
		return c === "ok"
			? m.crew_workspace_sidebar_footer_server_online()
			: c === "unreachable"
				? m.crew_workspace_sidebar_footer_server_unreachable()
				: m.crew_workspace_sidebar_footer_server_connecting();
	};
</script>

<!-- Footer: the crew server pill -->
<div class="dm-footer">
	<div class="footer-pill-wrap">
		{#if remoteServers.length === 0}
			<button
				class="footer-pill footer-pill--launch"
				onclick={() => crewOnboarding.openAt("connect")}
				aria-label={m.crew_workspace_sidebar_footer_add_a_crew_server()}
			>
				<CrewFlag size={13} />
				<span>{m.crew_workspace_sidebar_footer_add_a_crew_server()}</span>
			</button>
		{:else}
			<DropdownMenu side="top" align="start">
				{#snippet triggerChild(props)}
					<button {...props} class="footer-pill" aria-label={remoteServers[0].name}>
						<CrewFlag size={13} />
						<span class="server-dot" class:online={allOnline} aria-hidden="true"></span>
						<span class="footer-server-name">{remoteServers[0].name}</span>
						{#if paused}<span class="paused-tag">{m.crew_workspace_sidebar_footer_paused()}</span>{/if}
						{#if whatsNew.unseen}<span class="news-dot" aria-hidden="true"></span>{/if}
					</button>
				{/snippet}
				<DropdownMenuItem onclick={onintegrations}>
					{#snippet icon()}<Plug2 size={13} />{/snippet}
					{m.crew_workspace_integrations_catalog_integrations()}
					<span class="integration-status" class:integration-status--on={connectedCount > 0}>
						{connectedCount > 0
							? m.crew_workspace_integrations_connected_count({ count: connectedCount })
							: m.crew_workspace_sidebar_footer_manage()}
					</span>
				</DropdownMenuItem>
				<DropdownMenuSeparator />
				<DropdownMenuLabel>{m.crew_workspace_sidebar_footer_servers()}</DropdownMenuLabel>
				{#each remoteServers as h (h.key)}
					{@const unreachable = crew.connOf(h) === "unreachable"}
					<DropdownMenuItem onclick={() => (unreachable ? void crew.retryServer(h.key) : onsettings())}>
						{#snippet icon()}
							<span class="server-dot" class:online={crew.connOf(h) === "ok"} aria-hidden="true"></span>
						{/snippet}
						{crewServerLabel(h.name)}
						<span class="integration-status">{statusText(h)}</span>
					</DropdownMenuItem>
					{#if unreachable}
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
				{#each remoteServers.filter((h) => crew.connOf(h) === "ok") as h (h.key)}
					<DropdownMenuItem onclick={() => void newGroup(h.key)}>
						{#snippet icon()}<FolderPlus size={13} />{/snippet}
						{m.crew_workspace_sidebar_new_group()}{remoteServers.length > 1
							? ` · ${crewServerLabel(h.name)}`
							: ""}
					</DropdownMenuItem>
				{/each}
				<DropdownMenuSeparator />
				<DropdownMenuItem onclick={() => void togglePauseAll()}>
					{#snippet icon()}
						{#if paused}<Play size={13} />{:else}<Pause size={13} />{/if}
					{/snippet}
					{paused
						? m.crew_workspace_sidebar_footer_resume_all()
						: m.crew_workspace_sidebar_footer_pause_all()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={onsettings}>
					{#snippet icon()}<Settings size={13} />{/snippet}
					{m.crew_workspace_sidebar_footer_crew_server_settings()}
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
</div>

<style>
	/* ─── Footer: user + crew server pill ────────────────────────────── */
	.dm-footer {
		flex: none;
		display: flex;
		flex-direction: row;
		align-items: center;
		gap: 8px;
		padding: 8px var(--side-gutter);
		min-height: 48px;
		border-top: 1px solid var(--ca-border, rgba(255, 255, 255, 0.06));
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
		text-transform: uppercase;
		letter-spacing: 0.05em;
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
