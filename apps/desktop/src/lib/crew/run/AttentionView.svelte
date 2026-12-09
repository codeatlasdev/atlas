<!--
	What needs a person, across every crewmate: calls held for an answer, questions, parked cards, budget stops and
	failed tasks, oldest first, each with how long it has waited and what answering means. Opening an entry goes to its
	crewmate's chat at the task, where the answer is given. It clears when answered (hostd pushes the change).
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { ChevronRight } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { ageMs } from "#lib/crew/attention.ts";
	import { crewView } from "#lib/crew/crewView.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { fmtElapsed } from "../chat/taskView.ts";
	import { answerMeaning, attentionTitle } from "./attentionText.ts";

	// An age is counted from when the list was read: no timer ticks it (the list is read again on every change).
	onMount(() => void crew.loadAttention());

	const entries = $derived(crew.attentionEntries);
	const supported = $derived(crew.servers.some((h) => h.runCap));
	const error = $derived(crew.attentionError);
	/** Nothing was read yet from any server that has the list. */
	const loading = $derived(supported && Object.keys(crew.attention).length === 0);

	function open(hostKey: string, crewmateId: string, taskId: string) {
		crewView.value = "chat";
		crew.focusTask = taskId;
		void crew.select(hostKey, crewmateId);
	}
</script>

<section class="attention" aria-labelledby="attention-title">
	<header>
		<h2 id="attention-title">{m.crew_chat_header_needs_you()}</h2>
	</header>
	{#if error && entries.length === 0}
		<div class="state" role="alert">
			<p>{m.crew_run_attention_error()}</p>
			<Button size="sm" onclick={() => void crew.loadAttention()}>{m.common_action_retry()}</Button>
		</div>
	{:else if !supported}
		<div class="state"><p>{m.crew_run_attention_unsupported()}</p></div>
	{:else if loading}
		<div class="state" role="status">{m.common_state_loading()}</div>
	{:else if entries.length === 0}
		<div class="state" role="status">
			<p class="empty">{m.crew_run_attention_empty()}</p>
			<p class="hint">{m.crew_run_attention_empty_hint()}</p>
		</div>
	{:else}
		<ul>
			{#each entries as { hostKey, entry, readAt } (hostKey + ":" + entry.id)}
				<li data-kind={entry.kind}>
					<button
						class="entry"
						aria-label={m.crew_run_attention_open({ name: entry.crewmateName })}
						onclick={() => open(hostKey, entry.crewmateId, entry.taskId)}
					>
						<span class="who">{entry.crewmateName}</span>
						<span class="what">{attentionTitle(entry)}</span>
						<span class="means">{answerMeaning(entry) ?? ""}</span>
						<span class="age">
							{m.crew_run_attention_waiting({ age: fmtElapsed(ageMs(entry, readAt, readAt)) })}
						</span>
						<ChevronRight class="go" size={16} aria-hidden="true" />
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</section>

<style>
	.attention {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 28px clamp(24px, 6%, 80px);
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
	h2 {
		margin: 0;
		font-size: 18px;
		color: var(--ca-text-primary);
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
		padding: 10px 14px;
		border-radius: 12px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.entry:hover {
		background: var(--ca-vibrancy-fill);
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
	.means {
		text-decoration: underline dotted;
		text-underline-offset: 3px;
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
