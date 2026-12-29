<!-- A held call of a crew answered by voice: hostd decides what was said. -->
<script lang="ts">
	import { untrack } from "svelte";
	import type { PendingApproval } from "#lib/crew.ts";
	import { COMMENT_MAX } from "#lib/crew/permissionMode.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import VoiceMic from "./VoiceMic.svelte";

	let {
		approval: pa,
		chat,
		hostKey,
	}: { approval: PendingApproval; chat: ChatState; hostKey: string } = $props();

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

<!-- While the microphone is on, Escape stops it and forgets what was said. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	onkeydown={(e) => {
		if (e.key !== "Escape" || !voice.busy) return;
		e.preventDefault();
		e.stopPropagation();
		voice.cancel();
	}}
>
	<VoiceMic session={voice} unsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)} />
</div>
