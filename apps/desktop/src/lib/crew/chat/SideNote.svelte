<!--
	Under a message that could not start at once: the receipt ("Nami has it", what she is on) while the answer is written,
	and the mark on the answer once it is there.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { Zap } from "@lucide/svelte";
	import type { CrewmateTask } from "#lib/crew.ts";
	import { doingLine, sideNote, unansweredLine } from "#lib/crew/side.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { ChatState } from "./chat.svelte.ts";

	let { task, name, chat }: { task: CrewmateTask; name: string; chat: ChatState } = $props();

	const note = $derived(sideNote(task));
</script>

{#if note}
	<div class="side" data-side={note.side.state}>
		{#if note.receipt}
			<div class="receipt" role="status">
				<span class="has">{m.crew_side_has_it({ name })}</span>
				{#if note.side.doing}<span class="doing">{doingLine(note.side, Date.now())}</span>{/if}
				<span class="next">
					{note.side.state === "answering" ? m.crew_side_writing() : unansweredLine(note.side, name)}
				</span>
			</div>
		{:else}
			<div class="mark">
				<Zap size={12} aria-hidden="true" />
				<span>{note.mark}</span>
				{#if note.side.route === "now"}
					<Button size="sm" variant="ghost" onclick={() => void chat.doAfter(task)}>
						{m.crew_side_do_after()}
					</Button>
				{/if}
			</div>
		{/if}
	</div>
{/if}

<style>
	.receipt {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 2px 0 2px 10px;
		border-left: 2px solid var(--space-accent);
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.has {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	.mark {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.mark > :global(svg) {
		/* On the middle of the letters beside it (#1531). */
		position: relative;
		top: 0.5px;
		color: var(--space-accent);
	}
</style>
