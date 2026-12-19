<script lang="ts">
	/**
	 * FinishSetup — a crewmate an older client (or an old record) left at a setup step does not dead-end in a chat with
	 * no question: its chat column shows the same offer card as recruiting, filled from the record. Finish setup saves
	 * the fields and clears the step, which opens its chat.
	 */
	import { untrack } from "svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import "#lib/crew/chat/chat.css";
	import { msgIn } from "#lib/crew/motion.ts";
	import { m } from "#lib/i18n/m.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { RecruitFlow } from "./recruit.svelte.ts";

	let { crewmate, hostKey }: { crewmate: Crewmate; hostKey: string } = $props();

	// One flow per mount (the chat keys it by crewmate): a refresh of the record, say a phone edit, must not reset what is
	// being edited.
	const flow = untrack(() => RecruitFlow.finishing(crewmate, hostKey));
</script>

<div class="finish thread">
	<div class="stage">
		<CrewmateFace
			seed={crewmate.id}
			look={flow.draft.look}
			state="idle"
			size={120}
			track
			react={flow.react}
		/>
	</div>
	<div class="msg-in" in:msgIn>
		<div class="msg-in-body">
			<div class="bubble in">{m.crew_recruit_finish_intro()}</div>
			<Lazy load={() => import("./OfferCard.svelte")} props={{ flow }} />
		</div>
	</div>
</div>

<style>
	.finish {
		padding-top: 24px;
	}
	.stage {
		display: flex;
		justify-content: center;
		padding-bottom: 8px;
	}
</style>
