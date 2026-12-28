<!--
	What a crew's held call has besides the shared card: the conditions of the rule that held it, another try at reading
	a large input, and the answer by voice (hostd decides what was said).
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import type { PendingApproval } from "#lib/crew.ts";
	import { COMMENT_MAX } from "#lib/crew/permissionMode.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import VoiceMic from "./VoiceMic.svelte";

	let {
		approval: pa,
		chat,
		hostKey,
		locked,
	}: { approval: PendingApproval; chat: ChatState; hostKey: string; locked: boolean } = $props();

	/** The wording of a held merge's failed conditions (#1325): a card that has none never loads it. */
	let conditionWords = $state<typeof import("./mergeConditions.ts")>();
	$effect(() => {
		if (pa.rule?.conditions?.some((c) => c.failed?.length) && !conditionWords) {
			void import("./mergeConditions.ts").then((words) => (conditionWords = words));
		}
	});

	// One card per request: the microphone is this call's.
	const voice = untrack(() =>
		chat.voiceAnswer(
			"approval",
			(transcript) => chat.approvalVoice(pa.pane_key, pa.req, transcript),
			(_, view) => {
				if (view.decided && "allow" in view.decided) chat.approvedByVoice(pa.req, view.decided.allow);
				// A comment is left in the box, for the person to send as the reason of a no.
				else if (view.note) void chat.box?.prepend(view.note.slice(0, COMMENT_MAX));
			},
		),
	);
</script>

{#each conditionWords?.failedConditionLines(pa.rule?.conditions) ?? [] as line}
	<p>{line}</p>
{/each}
{#if chat.wholeInputs[pa.req]?.failed}
	<div>
		<Button size="sm" variant="outlined" tone="neutral" onclick={() => void chat.readInput(pa.pane_key, pa.req)}
			>{m.crew_chat_approval_input_retry()}</Button
		>
	</div>
{/if}
{#if !locked}
	<!-- While the microphone is on, Escape stops it and forgets what was said. -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class="voice"
		onkeydown={(e) => {
			if (e.key !== "Escape" || !voice.busy) return;
			e.preventDefault();
			e.stopPropagation();
			voice.cancel();
		}}
	>
		<VoiceMic session={voice} unsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)} />
	</div>
{/if}

<style>
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
</style>
