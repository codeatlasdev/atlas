<!--
	A call that was held for a person and has been answered, as its own line in the thread: what was decided, when, and by
	whom (the person, a policy, the permission mode, a standing grant), or that nobody answered in time.
-->
<script lang="ts">
	import { Check, X } from "@lucide/svelte";
	import { answeredLine } from "#lib/crew/chat/answeredBy.ts";
	import type { Device } from "#lib/crew/chat/authors.ts";
	import { fmtTime } from "#lib/crew/chat/taskView.ts";
	import { toolName } from "#lib/crew/stepPhrase.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		tool,
		decision,
		source,
		at,
		by,
		device,
	}: {
		tool: string;
		/** `allow`, `deny` or `timeout`. */
		decision: string;
		/** `person`, `policy`, `mode`, `grant` or `none`. */
		source: string;
		/** When it was answered (ms). */
		at: number;
		/** Who answered, when it was another person (`answered_by` of hostd's event): the line says so instead of "by you". */
		by?: string;
		/** From where they answered, when hostd says. */
		device?: Device;
	} = $props();

	const what = $derived(tool ? toolName(tool) : m.crew_live_approval_a_call());
	const allowed = $derived(decision === "allow");
	const answeredBy = $derived(
		by && source === "person"
			? answeredLine({ allow: allowed, by, device }, fmtTime(at))
			: "",
	);
	const title = $derived(
		decision === "timeout"
			? m.crew_live_approval_timed_out({ tool: what })
			: allowed
				? m.crew_live_approval_allowed({ tool: what })
				: m.crew_live_approval_denied({ tool: what }),
	);
	const sourceText = $derived(
		source === "person"
			? m.crew_live_by_person()
			: source === "policy"
				? m.crew_live_by_policy()
				: source === "mode"
					? m.crew_live_by_mode()
					: source === "grant"
						? m.crew_live_by_grant()
						: "",
	);
</script>

<div class="approval-row" data-decision={decision}>
	{#if allowed}<Check size={12} aria-hidden="true" />{:else}<X size={12} aria-hidden="true" />{/if}
	{#if answeredBy}
		<span class="approval-answered">{answeredBy}</span>
		{#if tool}<span class="dim">· {what}</span>{/if}
	{:else}
		<span>{title}</span>
		{#if at}<span class="dim">· {fmtTime(at)}</span>{/if}
		{#if sourceText}<span class="dim">· {sourceText}</span>{/if}
	{/if}
</div>

<style>
	.approval-row {
		display: flex;
		align-items: center;
		gap: 5px;
		margin: 4px 0;
		padding: 2px 4px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		flex-wrap: wrap;
	}
	.approval-row[data-decision="allow"] {
		color: var(--ca-semantic-success);
	}
	.approval-row[data-decision="deny"],
	.approval-row[data-decision="timeout"] {
		color: var(--ca-semantic-error, #e03131);
	}
	.dim {
		color: var(--ca-text-secondary);
	}
</style>
