<!--
  The settings page of ONE crew server (#1318): its name, status and version, a switcher when there are several, and
  the sections in a left nav (the kit's AppSettings). The section names and order are the registry's (`crew-server`);
  every row keeps its registry id, so search and deep links arrive on the right row. A server that does not answer
  shows what this computer last read with every control off, and says why once, above the section.
-->
<script lang="ts">
	import { onDestroy, tick, untrack } from "svelte";
	import { AppSettings, Alert, Button, EmptyState, Select } from "@codeatlasdev/ui";
	import {
		Bell,
		Bot,
		BookOpen,
		Cpu,
		Mic,
		Plug,
		RotateCw,
		ServerCog,
		ShieldCheck,
		Smartphone,
		Users,
	} from "@lucide/svelte";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import BackButton from "#lib/shell/BackButton.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import { keptUpdates, ServerUpdate } from "#lib/crew/access/serverUpdate.svelte.ts";
	import Agents from "#lib/crew/settings/serverPage/Agents.svelte";
	import DevicesBlock from "#lib/crew/settings/DevicesBlock.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";
	import Integrations from "#lib/crew/settings/serverPage/Integrations.svelte";
	import Knowledge from "#lib/crew/settings/serverPage/Knowledge.svelte";
	import Notifications from "#lib/crew/settings/serverPage/Notifications.svelte";
	import HeaderMenu from "#lib/crew/settings/serverPage/HeaderMenu.svelte";
	import PauseButton from "#lib/crew/settings/serverPage/PauseButton.svelte";
	import Overview from "#lib/crew/settings/serverPage/Overview.svelte";
	import People from "#lib/crew/settings/serverPage/People.svelte";
	import Permissions from "#lib/crew/settings/serverPage/Permissions.svelte";
	import Resources from "#lib/crew/settings/serverPage/Resources.svelte";
	import Voice from "#lib/crew/settings/serverPage/Voice.svelte";
	import { SERVER_SECTIONS, type ServerSection } from "#lib/crew/settings/serverPage/sections.ts";
	import type { CrewPanel } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { hereForProjects, ofSomeProjects } from "#lib/crew/people/hereFor.ts";
	import { ownerOnlyReason, readRole } from "#lib/crew/people/people.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import OwnerOnlyRow from "#lib/crew/join/OwnerOnlyRow.svelte";
	import Group from "#lib/settings/Group.svelte";
	import PageHead from "#lib/settings/PageHead.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { REGISTRY } from "#lib/settings/index.ts";
	import { m } from "#lib/i18n/m.ts";
	import Art from "#lib/art/Art.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";

	let { panel }: { panel: Extract<CrewPanel, { kind: "settings" }> } = $props();

	// svelte-ignore state_referenced_locally
	const hostKey = panel.hostKey;
	const server = $derived(crew.servers.find((h) => h.key === hostKey)!);
	const name = $derived(crewServerLabel(server.name));
	const conn = $derived(crew.connOf(server));
	const online = $derived(conn === "ok");
	const servers = $derived(crew.servers.filter((h) => h.key !== ""));

	// What this person may change: the owner everything, anyone else the sections that are theirs. Read once the server answers
	// (the People section reads it too, with the list).
	const ownerOnly = $derived(ownerOnlyReason(hostKey, name));
	// Somebody who is here for some projects of the server is shown what is theirs: the rest is refused to them, reading included.
	let partial = $state(untrack(() => hereForProjects(hostKey)));
	$effect(() => {
		if (online) untrack(() => void readRole(hostKey).then((p) => p && (partial = ofSomeProjects(p))));
	});
	const shown = $derived(
		SERVER_SECTIONS.filter((id) => !partial || ["overview", "people", "notifications"].includes(id)),
	);

	// Made once per page (see ServerRow): it reads the version the header and the Overview row show.
	const update =
		keptUpdates[hostKey] ?? new ServerUpdate(hostKey, { app: () => updates.info?.app.version ?? null });
	$effect(() => {
		if (online) untrack(() => void update.readVersion());
	});

	// ─── sections, from the registry ──────────────────────────────────────────────────────────────────────────────
	const category = REGISTRY.find((c) => c.id === "crew-server")!;
	const ICONS: Record<ServerSection, typeof Bot> = {
		overview: ServerCog,
		people: Users,
		permissions: ShieldCheck,
		agents: Bot,
		integrations: Plug,
		notifications: Bell,
		resources: Cpu,
		voice: Mic,
		knowledge: BookOpen,
		devices: Smartphone,
	};
	const tabs = $derived(
		shown.map((id) => ({
			value: id,
			label: category.pages.find((p) => p.id === id)!.label!,
			icon: ICONS[id],
		})),
	);
	const section = $derived(shown.includes(panel.section) ? panel.section : "overview");
	const page = $derived(category.pages.find((p) => p.id === section)!);

	// ─── a server that does not answer ────────────────────────────────────────────────────────────────────────────
	// What this page showed while the server answered stays (frozen) when it stops; what it never read is not made up.
	const seen = $state<Record<string, true>>({});
	/** Bumped each time the server comes back after having dropped: the sections read their values again. */
	let epoch = $state(0);
	let dropped = false;
	$effect(() => {
		const ok = online;
		const key = section;
		untrack(() => {
			if (ok) {
				seen[key] = true;
				if (dropped) {
					dropped = false;
					epoch++;
				}
			} else if (seen[key]) dropped = true;
		});
	});
	// The sections whose values live in this computer's store show them even when nothing was read from the server.
	const fromStore = (s: ServerSection) => s === "overview" || s === "permissions";
	const readable = $derived(online || seen[section] || fromStore(section));

	// ─── deep link: reveal the row a search hit or a link names ───────────────────────────────────────────────────
	// A card that reads its server first shows a "loading" row under the same id and then another element: the reveal
	// follows the id for a few seconds, so what the person arrives at is the row that stays, not the one that went.
	const REVEAL_FOR_MS = 4000;
	let paneEl = $state<HTMLElement>();
	/** The whole page: a row a link names may be in the header. */
	let pageEl = $state<HTMLElement>();
	let revealing: { off: () => void } | undefined;
	const stopRevealing = () => revealing?.off();
	// The kit's content keeps its place between tabs: another section starts at its top.
	$effect(() => {
		void section;
		paneEl?.scrollIntoView({ block: "start" });
	});
	// `crewNav.revealed()` clears the item, which re-runs this effect: the watch outlives the run and ends with its time
	// or the next link (or the page).
	$effect(() => {
		const id = panel.item;
		if (!id) return;
		void section;
		stopRevealing();
		const shown = new WeakSet<Element>();
		let watcher: MutationObserver | undefined;
		let stop: ReturnType<typeof setTimeout> | undefined;
		let gone = false;
		revealing = {
			off: () => {
				gone = true;
				watcher?.disconnect();
				clearTimeout(stop);
			},
		};
		const reveal = () => {
			const row = pageEl?.querySelector<HTMLElement>(`[data-setting="${id}"]`);
			if (!row || shown.has(row)) return;
			shown.add(row);
			row.scrollIntoView({ block: "center", behavior: "smooth" });
			row.classList.add("flash");
			setTimeout(() => row.classList.remove("flash"), 1500);
		};
		void (async () => {
			await tick();
			await new Promise((r) => requestAnimationFrame(r));
			if (gone) return;
			reveal();
			crewNav.revealed();
			if (!pageEl) return;
			watcher = new MutationObserver(reveal);
			watcher.observe(pageEl, { childList: true, subtree: true });
			stop = setTimeout(() => watcher?.disconnect(), REVEAL_FOR_MS);
		})();
	});
	onDestroy(stopRevealing);

	function keydown(e: KeyboardEvent) {
		if (e.key !== "Escape" || e.defaultPrevented) return;
		if (shell.canGo(-1)) shell.go(-1);
		else crewNav.closePanel();
	}
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
	class="server-page"
	data-ground
	bind:this={pageEl}
	aria-label={m.crew_server_page_label({ name })}
	onkeydown={keydown}
>
	<header class="bar">
		<ShowSidebar />
		<BackButton fallback={() => crewNav.closePanel()} />
	</header>
	<div class="head">
		<div class="ident">
			<h1>
				<span class="dot" class:ok={online} aria-hidden="true"></span>
				{name}
			</h1>
			<p class="facts">
				{conn === "ok"
					? m.crew_workspace_sidebar_footer_server_online()
					: conn === "updating"
						? m.crew_workspace_sidebar_footer_server_updating()
						: conn === "unreachable"
							? m.crew_workspace_sidebar_footer_server_unreachable()
							: m.crew_workspace_sidebar_footer_server_connecting()}
				{#if update.version}· {m.crew_server_page_version({ version: update.version })}{/if}
				{#if server.paused}· {m.crew_workspace_sidebar_footer_paused()}{/if}
			</p>
		</div>
		<div class="actions">
			<PauseButton {hostKey} />
			{#if servers.length > 1}
				<div class="switcher">
					<Select
						size="sm"
						label={m.crew_server_page_switch()}
						hideLabel
						value={hostKey}
						options={servers.map((h) => ({ value: h.key, label: crewServerLabel(h.name) }))}
						onchange={(v) => crewNav.openSettings({ hostKey: v, section })}
					/>
				</div>
			{/if}
			<HeaderMenu />
		</div>
	</div>

	<!-- Not `embedded`: the kit then keeps the nav in place and scrolls the content itself (#1525). -->
	<AppSettings {tabs} activeTab={section} onTabChange={(v) => crewNav.openSettings({ hostKey, section: v })}>
		{#snippet children()}
			<div class="pane" bind:this={paneEl}>
				<!-- The Overview says it itself, in its own picture. -->
				{#if !online && conn !== "updating" && section !== "overview"}
					<Alert
						severity={conn === "unreachable" ? "warning" : "info"}
						title={conn === "unreachable"
							? m.crew_server_page_offline_title({ name })
							: m.crew_server_page_connecting_title({ name })}
					>
						{conn === "unreachable"
							? m.crew_server_page_offline_hint({
									reason: server.error ?? m.crew_server_page_offline_no_reason(),
								})
							: m.crew_server_page_connecting_hint()}
						{#if conn === "unreachable"}
							<Button
								size="sm"
								variant="outlined"
								disabled={server.retrying}
								onclick={() => void crew.retryServer(hostKey)}
							>
								{#snippet leading()}<RotateCw size={13} aria-hidden="true" />{/snippet}
								{m.common_action_retry()}
							</Button>
						{/if}
					</Alert>
				{/if}

				<!-- The Overview shows what it is; a sentence over it would only push it down. -->
				<PageHead
					title={page.label!}
					description={section === "overview" || (partial && section === "notifications")
						? undefined
						: page.description}
				/>

				{#key `${section}:${epoch}`}
					{#if !readable}
						<EmptyState
							title={m.crew_server_page_not_read_title()}
							description={m.crew_server_page_not_read_hint({ name })}
						>
							{#snippet art()}<Art scene="server-unread" />{/snippet}
						</EmptyState>
					{:else if section === "overview"}
						<Overview {hostKey} name={server.name} {update} {ownerOnly} {partial} />
					{:else if section === "people"}
						<Frozen frozen={!online}><People {hostKey} name={server.name} /></Frozen>
					{:else if section === "permissions"}
						<Frozen frozen={!online} {ownerOnly}><Permissions {hostKey} /></Frozen>
					{:else if section === "agents"}
						<Agents {hostKey} name={server.name} frozen={!online} {ownerOnly} />
					{:else if section === "integrations"}
						<Frozen frozen={!online} {ownerOnly}><Integrations {hostKey} name={server.name} /></Frozen>
					{:else if section === "notifications"}
						<Notifications {hostKey} frozen={!online} {ownerOnly} {partial} />
					{:else if section === "resources"}
						<Frozen frozen={!online} {ownerOnly}><Resources {hostKey} name={server.name} /></Frozen>
					{:else if section === "voice"}
						<Frozen frozen={!online} {ownerOnly}><Voice {hostKey} /></Frozen>
					{:else if section === "knowledge"}
						<Frozen frozen={!online}><Knowledge {hostKey} {ownerOnly} /></Frozen>
					{:else if section === "devices"}
						{#if ownerOnly}
							<Group>
								<Row id="crew-devices" label={m.crew_people_devices_title()} description={ownerOnly}>
									<Button
										size="sm"
										variant="outlined"
										onclick={() => crewNav.openSettings({ hostKey, section: "people" })}
									>
										{m.crew_people_devices_open()}
									</Button>
								</Row>
							</Group>
						{:else}
							<Frozen frozen={!online}>
								<!-- Pairing and listing devices is the owner's: `mobile_*` is refused to a paired device. -->
								{#if crew.isJoined(hostKey)}
									<Group title={m.crew_access_devices_title()}>
										<OwnerOnlyRow {hostKey} name={server.name} id="crew-devices" />
									</Group>
								{:else}
									<DevicesBlock {hostKey} name={server.name} />
								{/if}
							</Frozen>
						{/if}
					{/if}
				{/key}
			</div>
		{/snippet}
	</AppSettings>
</section>

<style>
	.server-page {
		position: relative;
		flex: 1;
		min-height: 0;
		min-width: 0;
		display: flex;
		flex-direction: column;
		background: var(--ca-surface-base);
		/* The gutter the kit's settings read: the content's edge sits under the server's name. */
		--ca-page-px: 28px;
	}
	.bar {
		flex: none;
		display: flex;
		align-items: center;
		padding: 8px 12px 0;
	}
	.head {
		flex: none;
		display: flex;
		flex-wrap: wrap;
		align-items: flex-start;
		justify-content: space-between;
		gap: 10px 16px;
		padding: 4px 28px 14px;
	}
	.ident {
		flex: 1 1 200px;
		min-width: 0;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
	}
	h1 {
		margin: 0;
		/* As tall as the switcher beside it, so the name and the control sit on one line. */
		min-height: 32px;
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 20px;
		font-weight: 650;
		letter-spacing: -0.015em;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	.dot {
		flex: none;
		width: 9px;
		height: 9px;
		border-radius: 50%;
		background: var(--ca-semantic-warning, #e8a33d);
	}
	.dot.ok {
		background: var(--ca-semantic-success, #2f9e44);
	}
	.facts {
		margin: 2px 0 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.switcher {
		flex: none;
		width: 200px;
	}
	.server-page :global(.ca-app-settings) {
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	/* One reading column, like the Settings dialog: rows keep a comfortable measure on a wide window. */
	.pane {
		max-width: 780px;
		width: 100%;
		display: flex;
		flex-direction: column;
		gap: 22px;
		/* Brought to its start, the padding above the pane shows too. */
		scroll-margin-top: var(--ca-space-6);
	}
	.pane > :global(*) {
		flex-shrink: 0;
	}
</style>
