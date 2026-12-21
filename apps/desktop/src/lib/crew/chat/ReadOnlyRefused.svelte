<!--
	Under a finished read-only task that hostd refused calls: what happened, and the one way past it. Never a silent upgrade:
	"Run again with changes allowed" sends the same request as a new task that may change things, and the owner presses it.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import type { CrewmateTask } from "#lib/crew.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { ChatState } from "./chat.svelte.ts";

	let { task: t, chat }: { task: CrewmateTask; chat: ChatState } = $props();
</script>

<div class="refused" data-read-only-refused role="note">
	<p class="text">{m.crew_chat_read_only_refused({ count: t.read_only_refused ?? 0 })}</p>
	<Button size="sm" onclick={() => void chat.runAgainWithChanges(t)}>
		{m.crew_chat_read_only_run_again()}
	</Button>
</div>

<style>
	.refused {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		margin-top: 6px;
		padding: 10px 12px;
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-vibrancy-fill);
		max-width: 520px;
	}
	.text {
		margin: 0;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
</style>
