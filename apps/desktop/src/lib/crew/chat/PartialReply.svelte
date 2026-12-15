<!--
	What a crewmate wrote before its task was stopped or failed: the last message it streamed, quiet, under the outcome, so the
	words it had are not lost with the run. (A task that finished has its reply; this is for the ones that have none.)
-->
<script lang="ts">
	import StreamMarkdown from "#lib/crew/run/StreamMarkdown.svelte";
	import { heardMessages } from "#lib/crew/streamText.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import Foldable from "./Foldable.svelte";
	import { expandKey } from "./taskView.ts";

	let { taskId, chat }: { taskId: string; chat: ChatState } = $props();

	const last = $derived(heardMessages(crew.texts[taskId]).at(-1));
	const key = $derived(expandKey.partial(taskId));
</script>

{#if last}
	<div class="partial">
		<Foldable open={chat.expandedResults.has(key)} ontoggle={(on) => chat.setExpanded(key, on)}>
			<StreamMarkdown text={last.text} open={false} />
		</Foldable>
	</div>
{/if}
