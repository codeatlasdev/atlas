<!--
  The sidebar of a server the person is in: its name as the door to its Overview, its Organization and who lives there.
  It stands where the project stands, so no project looks like the current place (`shell/here.svelte.ts`). The Board is
  the sidebar's own entry above, which opens this server's.
-->
<script lang="ts">
	import { Network } from "@lucide/svelte";
	import CrewList from "#lib/place/CrewList.svelte";
	import { loadOrigins } from "#lib/place/origins.svelte.ts";
	import SidePlace from "#lib/shell/side/SidePlace.svelte";
	import ServerFace from "#lib/shell/side/ServerFace.svelte";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { showView } from "#lib/crew/crewViews.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { here } from "#lib/shell/here.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import "#lib/shell/side/side.css";

	let { hostKey }: { hostKey: string } = $props();

	const server = $derived(crew.servers.find((h) => h.key === hostKey));
	const name = $derived(crewServerLabel(server?.name ?? hostKey));
	const conn = $derived(server ? crew.connOf(server) : "loading");
	const overview = $derived(crewNav.panel?.kind === "settings");
	const state = $derived(
		conn === "unreachable"
			? m.crew_workspace_sidebar_footer_server_unreachable()
			: conn === "updating"
				? m.crew_workspace_sidebar_footer_server_updating()
				: conn !== "ok"
					? m.crew_workspace_sidebar_footer_server_connecting()
					: server?.paused
						? m.crew_workspace_sidebar_footer_paused()
						: m.crew_workspace_sidebar_footer_server_online(),
	);
	$effect(() => loadOrigins(store.projects));
</script>

<button
	class="server side-row"
	data-on={overview || undefined}
	aria-current={overview ? "page" : undefined}
	title={name}
	onclick={() => crewNav.openSettings({ hostKey })}
>
	<ServerFace id={hostKey} size={22} />
	<span class="words">
		<span class="name">{name}</span>
		<span class="state" class:warn={conn !== "ok" || server?.paused}>{state}</span>
	</span>
</button>
<SidePlace
	icon={Network}
	label={m.crew_org_title()}
	active={here.page?.id.startsWith("organization:") ?? false}
	onclick={() => showView("organization")}
/>
<CrewList filter="" server={hostKey} />

<style>
	.server {
		display: flex;
		flex: none;
		align-items: center;
		gap: 8px;
		min-width: 0;
		width: 100%;
		margin-top: 6px;
		padding: 5px 8px;
		border: 0;
		background: none;
		font: inherit;
		text-align: left;
		color: var(--ca-text-primary);
	}
	.words {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 13px;
		font-weight: 600;
	}
	.state {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.state.warn {
		color: var(--ca-semantic-warning);
	}
</style>
