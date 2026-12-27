<!--
	What needs a person, across every crewmate: calls held for an answer, questions, parked cards, budget stops and
	failed tasks, oldest first, each with how long it has waited. A row is answered where it stands (Allow / Deny, the
	plain values of a card, Dismiss for a failed task: `AttentionActions`); what only the chat can answer says Review.
	Opening a row goes to its crewmate's chat at the task. It clears when answered (hostd pushes the change).
-->
<script lang="ts">
	import { deliveriesText } from "#lib/crew/chat/taskNotes.ts";
	import { onMount } from "svelte";
	import { ChevronRight } from "@lucide/svelte";
	import { Button, SegmentedControl, Skeleton } from "@codeatlasdev/ui";
	import { clock } from "#lib/clock.svelte.ts";
	import { ageMs, hasOwners, mineOf } from "#lib/crew/attention.ts";
	import { loadSharedPeople, roleOn, sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import AttentionActions from "#lib/crew/board/AttentionActions.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import { m } from "#lib/i18n/m.ts";
	import Art from "#lib/art/Art.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import ServerStatus from "#lib/crew/workspace/ServerStatus.svelte";
	import { fmtElapsed } from "../chat/taskView.ts";
	import { answerMeaning, attentionTitle, whoLine } from "./attentionText.ts";

	onMount(() => void crew.loadAttention());

	// An age is what hostd said when the list was read plus the time since: it ticks while the list sits unchanged.
	let now = $state(Date.now());
	$effect(() => clock.every(30_000, () => (now = Date.now())));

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
	const error = $derived(crew.attentionError);
	/** Servers that do not answer at all: named, each with its own Retry. */
	const down = $derived(crew.servers.filter((h) => crew.connOf(h) === "unreachable"));
	/** Nothing was read yet from any server that has the list. */
	const loading = $derived(supported && Object.keys(crew.attention).length === 0);

	function open(hostKey: string, crewmateId: string, taskId: string) {
		void crewNav.openChat(hostKey, crewmateId, taskId);
	}
</script>

<section class="attention" aria-labelledby="attention-title">
	<ViewHeader>
		{#snippet start()}<h2 id="attention-title">{m.crew_chat_header_needs_you()}</h2>{/snippet}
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
		{#if error && entries.length === 0}
			<div class="state" role="alert">
				<Art scene={down.length ? "server-unreachable" : "server-unread"} size="lg" />
				{#each down as server (server.key)}
					<ServerStatus {server} />
				{:else}
					<p>{m.crew_run_attention_error()}</p>
					<Button size="sm" onclick={() => void crew.loadAttention()}>{m.common_action_retry()}</Button>
				{/each}
			</div>
		{:else if !supported}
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
		{:else if entries.length === 0}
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
			<ul>
				{#each entries as { hostKey, entry, readAt } (hostKey + ":" + entry.id)}
					<li data-kind={entry.kind}>
						<div class="item">
							<button
								class="entry"
								aria-label={m.crew_run_attention_open({ name: entry.crewmateName })}
								onclick={() => open(hostKey, entry.crewmateId, entry.taskId)}
							>
								<span class="who">{entry.crewmateName}</span>
								<span class="what">{attentionTitle(entry)}</span>
								<span class="means">
									{[
										answerMeaning(entry),
										whoLine(entry, sharedPeople(hostKey)?.people, scope === "everyone"),
										deliveriesText({ deliveries: entry.unreached }, entry.forMember),
									]
										.filter(Boolean)
										.join(" · ")}
								</span>
								<span class="age">
									{m.crew_run_attention_waiting({ age: fmtElapsed(ageMs(entry, readAt, now)) })}
								</span>
								<ChevronRight class="go" size={16} aria-hidden="true" />
							</button>
							<div class="act">
								<AttentionActions
									{hostKey}
									{entry}
									onopen={() => open(hostKey, entry.crewmateId, entry.taskId)}
								/>
							</div>
						</div>
					</li>
				{/each}
			</ul>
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
	.item {
		box-sizing: border-box;
		width: 100%;
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 10px 14px;
		border-radius: 12px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.item:hover {
		background: var(--ca-vibrancy-fill);
	}
	.act:empty {
		display: none;
	}
	.entry {
		all: unset;
		box-sizing: border-box;
		width: 100%;
		cursor: pointer;
		display: grid;
		grid-template-columns: 140px 1fr auto 16px;
		grid-template-areas:
			"who what age go"
			"who means age go";
		column-gap: 14px;
		row-gap: 2px;
	}
	.entry:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	li[data-kind="failed"] .what {
		color: var(--ca-semantic-error, #e03131);
	}
	.entry :global(.go) {
		grid-area: go;
		align-self: center;
		color: var(--ca-text-secondary);
	}
	.entry:hover :global(.go),
	.entry:focus-visible :global(.go) {
		color: var(--ca-text-primary);
	}
	.who {
		grid-area: who;
		font-weight: 600;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.what {
		grid-area: what;
		color: var(--ca-text-primary);
		font-size: 13.5px;
	}
	.means {
		grid-area: means;
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.age {
		grid-area: age;
		align-self: center;
		color: var(--ca-text-secondary);
		font-size: 12px;
		font-variant-numeric: tabular-nums;
	}
</style>
