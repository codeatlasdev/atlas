<!--
	What needs a person, across every crewmate: calls held for an answer, questions, parked cards, budget stops and
	failed tasks, oldest first, each with how long it has waited. A row is answered where it stands (Allow / Deny, the
	plain values of a card, Dismiss for a failed task: `AttentionActions`); what only the chat can answer says Review.
	Opening a row goes to its crewmate's chat at the task. It clears when answered (hostd pushes the change).
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { ChevronRight } from "@lucide/svelte";
	import { Button, Skeleton } from "@codeatlasdev/ui";
	import { clock } from "#lib/clock.svelte.ts";
	import { ageMs } from "#lib/crew/attention.ts";
	import AttentionActions from "#lib/crew/board/AttentionActions.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import ViewHeader from "#lib/crew/ViewHeader.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { fmtElapsed } from "../chat/taskView.ts";
	import { answerMeaning, attentionTitle } from "./attentionText.ts";

	onMount(() => void crew.loadAttention());

	// An age is what hostd said when the list was read plus the time since: it ticks while the list sits unchanged.
	let now = $state(Date.now());
	$effect(() => clock.every(30_000, () => (now = Date.now())));

	const entries = $derived(crew.attentionEntries);
	const supported = $derived(crew.servers.some((h) => h.runCap));
	const error = $derived(crew.attentionError);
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
		{#if error && entries.length === 0}
			<div class="state" role="alert">
				<p>{m.crew_run_attention_error()}</p>
				<Button size="sm" onclick={() => void crew.loadAttention()}>{m.common_action_retry()}</Button>
			</div>
		{:else if !supported}
			<div class="state"><p>{m.crew_run_attention_unsupported()}</p></div>
		{:else if loading}
			<ul aria-busy="true" aria-label={m.common_state_loading()}>
				{#each [0, 1, 2] as i (i)}
					<li><div class="item"><Skeleton variant="rounded" height={44} /></div></li>
				{/each}
			</ul>
		{:else if entries.length === 0}
			<div class="state" role="status">
				<p class="empty">{m.crew_run_attention_empty()}</p>
				<p class="hint">{m.crew_run_attention_empty_hint()}</p>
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
								<span class="means">{answerMeaning(entry) ?? ""}</span>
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
	.state {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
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
