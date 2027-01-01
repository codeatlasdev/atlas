<script lang="ts">
	/**
	 * AttentionActions — the answers of one attention entry, given where the entry is shown (a Needs you row, a board
	 * card): Allow / Deny, the plain values of a card, Dismiss for a failed task, and "Review" (the chat) for what only
	 * the chat can answer. One button is busy while its call runs; a refusal is said in a toast and the entry stays.
	 */
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { PendingApproval } from "#lib/crew.ts";
	import type { AttentionEntry } from "#lib/crew/attention.ts";
	import {
		answerEntry,
		INPUT_UNSEEN,
		inPlaceValues,
		needsReview,
		valueLabel,
	} from "#lib/crew/board/attentionActions.ts";
	import MergeReady from "#lib/crew/prs/MergeReady.svelte";
	import { authorName } from "#lib/crew/chat/authors.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		hostKey,
		entry,
		held,
		onopen,
	}: {
		hostKey: string;
		entry: AttentionEntry;
		/** The call the entry waits for, as the row beside these answers says it. */
		held?: PendingApproval;
		/** Show the entry in its chat: for what the list cannot answer, and for a call hostd wants read first. */
		onopen: () => void;
	} = $props();

	const values = $derived(inPlaceValues(entry, held));
	const review = $derived(needsReview(entry, held));
	/** A yes of any kind is among the answers. Without one, looking comes first: No is never where Yes was in the row above. */
	const positive = $derived(values.some((v) => v !== "deny" && v !== "dismiss"));
	let busy = $state<string | null>(null);

	async function answer(value: string) {
		if (busy) return;
		busy = value;
		try {
			await answerEntry(hostKey, entry, value, undefined, held);
			await crew.loadAttention(hostKey);
		} catch (e) {
			// A call with a large input is read in the chat before it can be allowed: go there, say so.
			if ((e as { code?: string }).code === INPUT_UNSEEN) {
				toast.info(m.crew_run_attention_read_first());
				onopen();
			} else toast.error(errText(e));
		} finally {
			busy = null;
		}
	}
</script>

{#if entry.kind === "merge_ready"}
	<MergeReady {hostKey} {entry} />
{:else if entry.forEndUser}
	<!-- A question to an end user of an app: the team reads whom it waits for and cannot answer it (#1394). -->
	<div class="waiting" role="status">
		{m.crew_chat_people_waiting_for({ who: authorName(entry.forEndUser) })}
	</div>
{:else if values.length > 0 || review}
	<div class="actions" role="group" aria-label={m.crew_run_attention_actions({ name: entry.crewmateName })}>
		{#if review && !positive}{@render look()}{/if}
		{#each values as v, i (v)}
			<Button
				size="sm"
				variant={i === 0 && v !== "deny" && v !== "dismiss" ? "filled" : "ghost"}
				loading={busy === v}
				disabled={busy !== null}
				onclick={() => void answer(v)}
			>
				{#if entry.kind === "needs"}
					{v === "skip" ? m.crew_live_need_skip() : m.crew_live_need_retry()}
				{:else}
					{valueLabel(v)}
				{/if}
			</Button>
		{/each}
		{#if review && positive}{@render look()}{/if}
	</div>
{/if}

{#snippet look()}
	<!-- Alone it is the row's one action and looks like one; beside the answers it is the quieter way. -->
	<Button size="sm" variant={positive ? "ghost" : "filled"} disabled={busy !== null} onclick={onopen}>
		<!-- What was asked is answered; only work to look at is reviewed. -->
		{entry.kind === "question" || entry.kind === "card" ? m.place_answer() : m.crew_run_attention_review()}
	</Button>
{/snippet}

<style>
	.waiting {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
	}
</style>
