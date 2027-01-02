<!--
  Overview of a crew server: is it well and is there something to do (how it is, one line while nothing is needed), then
  what it is doing now (what waits for the person, who works, who lives there), what it is connected to, its usage, and
  remove (pause is in the page's header). One piece says how it is, always at the top, so an update keeps its place while
  the server restarts. Removing stays available: a dead server is the one people remove.
-->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { errText } from "#lib/api.ts";
	import type { ServerUpdate } from "#lib/crew/access/serverUpdate.svelte.ts";
	import ServerRow from "#lib/crew/settings/ServerRow.svelte";
	import Frozen from "#lib/crew/settings/serverPage/Frozen.svelte";
	import Crewmates from "#lib/crew/settings/serverPage/home/Crewmates.svelte";
	import Links from "#lib/crew/settings/serverPage/home/Links.svelte";
	import Usage from "#lib/crew/settings/serverPage/home/Usage.svelte";
	import WorkingNow from "#lib/crew/settings/serverPage/home/WorkingNow.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { loadOrigins } from "#lib/place/origins.svelte.ts";
	import WaitingRows from "#lib/place/WaitingRows.svelte";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";

	let {
		hostKey,
		name,
		update,
		ownerOnly = null,
		partial = false,
	}: {
		hostKey: string;
		name: string;
		update: ServerUpdate;
		ownerOnly?: string | null;
		/** Here for some projects of the server only: what is about the whole of it is not theirs. */
		partial?: boolean;
	} = $props();

	const online = $derived(crew.serverOk(hostKey));
	const server = $derived(crew.servers.find((h) => h.key === hostKey));
	const mates = $derived((server?.crewmates ?? []).filter((c) => crew.statusOf(hostKey, c) !== "archived"));
	/** Something of this server's crew was read: an unanswered first read must not pass for an empty crew. */
	const known = $derived(online || mates.length > 0 || server?.conn === "loading");
	const waiting = $derived(crew.attentionEntries.filter((x) => x.hostKey === hostKey && x.entry.ready !== 0));
	$effect(() => loadOrigins(store.projects));

	async function remove() {
		const label = crewServerLabel(name);
		const ok = await confirmDialog(m.settings_agents_crew_remove_confirm({ name: label }), {
			confirmLabel: m.common_action_remove(),
			destructive: true,
		});
		if (!ok) return;
		try {
			await crew.removeServer(hostKey);
			marked("removed").success(m.settings_agents_crew_removed({ name: label }));
			crewNav.closePanel();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

<!-- Not inside `Frozen`: its Retry is what a server that does not answer needs. -->
<ServerRow {hostKey} {name} {update} {ownerOnly} waiting={waiting.length} />

{#if waiting.length > 0}
	<section class="waiting" aria-labelledby="home-waiting">
		<h3 id="home-waiting">{m.chat_decision_region()}</h3>
		<Frozen frozen={!online}><WaitingRows agents={[]} entries={waiting} /></Frozen>
	</section>
{/if}

{#if known}
	{#if mates.length > 0}<WorkingNow {hostKey} {mates} {online} />{/if}
	<Crewmates {hostKey} {mates} {online} recruits={!partial} groups={ownerOnly === null} />
{/if}

<!-- Asked of the server: without an answer every tile would say that it is not known. -->
{#if !partial && online}<Links {hostKey} {online} />{/if}

{#if online && !partial}
	<section class="health" aria-labelledby="home-health">
		<h3 id="home-health">{m.crew_server_page_home_health()}</h3>
		<Usage {hostKey} {online} />
	</section>
{/if}

<!-- Rarely needed: a quiet row at the end. It stays on while the server does not answer. -->
<Group>
	<Row
		id="crew-remove"
		label={m.settings_agents_crew_remove_server()}
		description={m.settings_agents_crew_remove_hint()}
	>
		<Button size="sm" variant="ghost" tone="danger" onclick={() => void remove()}>
			{m.common_action_remove()}
		</Button>
	</Row>
</Group>

<style>
	.waiting,
	.health {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h3 {
		margin: 0;
		padding: 0 2px;
		font-size: 13px;
		font-weight: 650;
		color: var(--ca-text-primary);
	}
</style>
