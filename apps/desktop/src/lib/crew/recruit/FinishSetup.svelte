<script lang="ts">
	/**
	 * FinishSetup — a crewmate an older client (or an old record) left at a setup step does not dead-end in a chat with
	 * no question: its chat column shows the same offer card as recruiting, filled from the record. Finish setup saves
	 * the fields and clears the step, which opens its chat.
	 */
	import { untrack } from "svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import MessageText from "#lib/chat/MessageText.svelte";
	import Speaker from "#lib/chat/Speaker.svelte";
	import { m } from "#lib/i18n/m.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { RecruitFlow } from "./recruit.svelte.ts";

	let { crewmate, hostKey }: { crewmate: Crewmate; hostKey: string } = $props();

	// One flow per mount (the chat keys it by crewmate): a refresh of the record, say a phone edit, must not reset what is
	// being edited.
	const flow = untrack(() => RecruitFlow.finishing(crewmate, hostKey));
</script>

<div class="finish">
	<Speaker name={crewmate.name}>
		{#snippet face()}<CrewmateFace
				seed={crewmate.id}
				look={flow.draft.look}
				state="idle"
				size={32}
				track
				react={flow.react}
			/>{/snippet}
	</Speaker>
	<MessageText text={m.crew_recruit_finish_intro()} />
	<Lazy load={() => import("./OfferCard.svelte")} props={{ flow }} />
</div>

<style>
	.finish {
		display: flex;
		flex-direction: column;
		gap: 6px;
		box-sizing: border-box;
		width: 100%;
		max-width: 776px;
		min-height: 0;
		margin: 0 auto;
		padding: 16px 20px;
		overflow-y: auto;
	}
</style>
