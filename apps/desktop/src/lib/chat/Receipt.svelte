<!-- An answered card stays as one line that says who and when (T10). -->
<script lang="ts">
	import { Check, Clock, X } from "@lucide/svelte";
	import { fmtTime } from "#lib/crew/chat/taskView.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		tone,
		text,
		who,
		at,
	}: { tone: "yes" | "no" | "late"; text: string; who?: string | undefined; at?: number | undefined } =
		$props();
</script>

<div class="receipt" data-tone={tone}>
	<span class="icon" aria-hidden="true">
		{#if tone === "yes"}<Check size={14} />{:else if tone === "no"}<X size={14} />{:else}<Clock
				size={14}
			/>{/if}
	</span>
	<span class="text" title={text}>{text}</span>
	<span class="side"
		>{[who ? m.chat_receipt_by({ who }) : "", at ? fmtTime(at) : ""].filter(Boolean).join(" · ")}</span
	>
</div>

<style>
	.receipt {
		display: flex;
		align-items: baseline;
		gap: 10px;
		min-width: 0;
		padding: 3px 0;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.icon {
		flex: none;
		align-self: center;
		display: grid;
		place-items: center;
		width: 16px;
		position: relative;
		top: 0.75px;
	}
	.receipt[data-tone="yes"] .icon {
		color: var(--ca-semantic-success);
	}
	.receipt[data-tone="no"] .icon,
	.receipt[data-tone="late"] .icon {
		color: var(--ca-semantic-warning);
	}
	.text {
		min-width: 0;
		/* `clip`, not `hidden`: the row keeps lining up on the words' baseline. */
		overflow: clip;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.side {
		flex: none;
		font-size: 11.5px;
	}
</style>
