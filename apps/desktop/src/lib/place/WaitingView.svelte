<script lang="ts">
	/**
	 * "Waiting for you": the one list of what stopped for the person, whoever it is and wherever it runs: the agents of
	 * this computer and every crewmate. A row is answered where it stands or one click from where it is answered; it
	 * clears when answered.
	 */
	import { onMount } from "svelte";
	import { Button, SegmentedControl, Skeleton } from "@codeatlasdev/ui";
	import { hasOwners, mineOf } from "#lib/crew/attention.ts";
	import { loadSharedPeople, roleOn, sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import ServerStatus from "#lib/crew/workspace/ServerStatus.svelte";
	import { useFirstRead } from "#lib/place/firstRead.svelte.ts";
	import WaitingRows from "#lib/place/WaitingRows.svelte";
	import ShowSidebar from "#lib/shell/ShowSidebar.svelte";
	import Art from "#lib/art/Art.svelte";
	import { openAgents } from "#lib/stores/openAgents.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	onMount(() => void crew.loadAttention());

	const all = $derived(crew.attentionEntries);
	// On a server with members every entry says whose it is (#1316): Mine is what only this person's answer settles, Everyone what
	// waits for any member. An operator starts on Mine; the owner, who is the last to be asked, on Everyone.
	const owned = $derived(hasOwners(all.map((x) => x.entry)));
	const hosts = $derived([
		...new Set(all.filter((x) => x.entry.forMember !== undefined).map((x) => x.hostKey)),
	]);
	$effect(() => {
		for (const h of hosts) void loadSharedPeople(h);
	});
	let picked = $state<"mine" | "everyone" | undefined>();
	const scope = $derived(picked ?? (hosts.some((h) => roleOn(h) === "operator") ? "mine" : "everyone"));
	const meOf = (hostKey: string) => sharedPeople(hostKey)?.people?.me;
	const entries = $derived(
		owned && scope === "mine" ? all.filter((x) => mineOf([x.entry], meOf(x.hostKey)).length > 0) : all,
	);
	const supported = $derived(crew.servers.some((h) => h.runCap));
	/** A crew at all: alone, only the agents of this computer are listed and nothing is said of servers. */
	const hasCrew = $derived(crew.servers.some((h) => h.key !== "" || h.crewmates.length > 0));
	const agents = $derived(openAgents().filter((x) => x.state === "blocked" || x.state === "waiting"));
	const nothing = $derived(entries.length === 0 && agents.length === 0);
	const error = $derived(crew.attentionError);
	/** Servers that do not answer at all: named, each with its own Retry. */
	const down = $derived(crew.servers.filter((h) => crew.connOf(h) === "unreachable"));
	const first = useFirstRead();
	/** At the start every list is drawn at once; later, while nothing was read from any server, it is still loading. */
	const loading = $derived(
		hasCrew && (!first.done || (supported && nothing && Object.keys(crew.attention).length === 0)),
	);
</script>

<section class="attention" aria-labelledby="attention-title">
	<ViewHeader>
		{#snippet start()}
			<ShowSidebar />
			<h2 id="attention-title">{m.chat_decision_region()}</h2>
		{/snippet}
	</ViewHeader>
	<div class="body">
		{#if owned}
			<div class="scope">
				<SegmentedControl
					size="sm"
					aria-label={m.crew_chat_people_filter_label()}
					value={scope}
					items={[
						{ value: "mine", label: m.crew_chat_people_filter_mine() },
						{ value: "everyone", label: m.crew_chat_people_filter_everyone() },
					]}
					onchange={(v) => (picked = v)}
				/>
			</div>
		{/if}
		{#if hasCrew && error && nothing}
			<div class="state" role="alert">
				<Art scene={down.length ? "server-unreachable" : "server-unread"} size="lg" />
				{#each down as server (server.key)}
					<ServerStatus {server} />
				{:else}
					<p>{m.crew_run_attention_error()}</p>
					<Button size="sm" onclick={() => void crew.loadAttention()}>{m.common_action_retry()}</Button>
				{/each}
			</div>
		{:else if hasCrew && !supported && nothing}
			<div class="state">
				<Art scene="server-old" />
				<p>{m.crew_run_attention_unsupported()}</p>
			</div>
		{:else if loading}
			<ul aria-busy="true" aria-label={m.common_state_loading()}>
				{#each [0, 1, 2] as i (i)}
					<li><div class="item"><Skeleton variant="rounded" height={44} /></div></li>
				{/each}
			</ul>
		{:else if nothing}
			<div class="state" role="status">
				{#if owned && scope === "mine"}
					<Art scene="filtered" />
					<p class="empty">{m.crew_chat_people_filter_mine_empty()}</p>
					<p class="hint">{m.crew_chat_people_filter_mine_empty_hint()}</p>
				{:else}
					<Art scene="nothing-needs-you" size="lg" />
					<p class="empty">{m.crew_run_attention_empty()}</p>
					<p class="hint">{m.crew_run_attention_empty_hint()}</p>
				{/if}
			</div>
		{:else}
			{#if error}
				<div class="stale" role="alert">
					{m.crew_run_attention_error()}
					<Button size="sm" variant="ghost" onclick={() => void crew.loadAttention()}>
						{m.common_action_retry()}
					</Button>
				</div>
			{/if}
			<WaitingRows {agents} {entries} everyone={scope === "everyone"} />
		{/if}
	</div>
</section>

<style>
	.attention {
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		/* The same side inset for the shared header and the list below it. */
		--view-head-inset: clamp(24px, 6%, 80px);
	}
	/* The list scrolls under the header, which stays put. */
	.body {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 14px var(--view-head-inset) 28px;
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
	h2 {
		margin: 0;
		font-size: 18px;
		color: var(--ca-text-primary);
	}
	.stale {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 12.5px;
		color: var(--ca-semantic-warning);
	}
	.scope {
		display: flex;
		justify-content: flex-end;
	}
	/* A state that owns the screen sits in its middle, picture, words and button as one group. */
	.state {
		margin-block: auto;
		display: flex;
		flex-direction: column;
		align-items: center;
		text-align: center;
		gap: 8px;
		color: var(--ca-text-secondary);
		font-size: 14px;
	}
	.state p {
		margin: 0;
	}
	.empty {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	.hint {
		font-size: 13px;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
</style>
