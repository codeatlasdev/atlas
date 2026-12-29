<!--
	What a crew's held call says besides the shared card: the conditions of the rule that held it, and another try at
	reading a large input.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import type { PendingApproval } from "#lib/crew.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import { otherArguments } from "./heldCalls.ts";
	import { inputOmitted } from "./taskView.ts";

	let { approval: pa, chat }: { approval: PendingApproval; chat: ChatState } = $props();

	/** The wording of a held merge's failed conditions (#1325): a card that has none never loads it. */
	let conditionWords = $state<typeof import("./mergeConditions.ts")>();
	$effect(() => {
		if (pa.rule?.conditions?.some((c) => c.failed?.length) && !conditionWords) {
			void import("./mergeConditions.ts").then((words) => (conditionWords = words));
		}
	});

	const rest = $derived(
		otherArguments(
			pa.tool_name ?? "",
			inputOmitted(pa.tool_input_omitted) ? chat.wholeInputs[pa.req]?.input : pa.tool_input,
		),
	);
</script>

{#if rest}<pre class="ca-selectable">{rest}</pre>{/if}

{#each conditionWords?.failedConditionLines(pa.rule?.conditions) ?? [] as line}
	<p>{line}</p>
{/each}
{#if chat.wholeInputs[pa.req]?.failed}
	<div>
		<Button
			size="sm"
			variant="outlined"
			tone="neutral"
			onclick={() => void chat.readInput(pa.pane_key, pa.req)}>{m.crew_chat_approval_input_retry()}</Button
		>
	</div>
{/if}

<style>
	pre {
		max-height: 120px;
		margin: 0;
		overflow: auto;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		font-family: var(--mono);
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
</style>
