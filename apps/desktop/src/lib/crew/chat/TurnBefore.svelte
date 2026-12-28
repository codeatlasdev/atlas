<!-- What stands above a task's message: where the unread ones begin, the day, what fired it and who handed it over. -->
<script lang="ts">
	import type { Component } from "svelte";
	import type { CrewmateTask } from "#lib/crew.ts";
	import { m } from "#lib/i18n/m.ts";
	import ReadOnlyChip from "./ReadOnlyChip.svelte";
	import { fmtDate } from "./taskView.ts";

	let {
		task: t,
		unread = false,
		day = false,
		from,
		triggerIcon: TrigIcon,
	}: {
		task: CrewmateTask;
		/** The first task newer than the last time the person looked. */
		unread?: boolean;
		day?: boolean;
		/** Who handed it over, or where it was typed when not here. */
		from?: string | undefined;
		triggerIcon?: Component | undefined;
	} = $props();
</script>

{#if unread}
	<div class="rule unread" role="separator"><span>{m.crew_chat_thread_new()}</span></div>
{/if}
{#if day}
	<div class="rule">{fmtDate(t.ts)}</div>
{/if}
{#if t.trigger_event && TrigIcon}
	<div class="line" role="note">
		<span aria-hidden="true"><TrigIcon size={14} /></span><em>{t.trigger_event.summary}</em>
	</div>
{/if}
{#if from}<div class="line end">· {from}</div>{/if}
{#if t.read_only}<div class="line end"><ReadOnlyChip /></div>{/if}

<style>
	.rule {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 12px 0 0;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.rule::before,
	.rule::after {
		content: "";
		flex: 1;
		height: 0.5px;
		background: var(--ca-outline-subtle);
	}
	.unread {
		font-weight: 700;
		letter-spacing: 0.05em;
		color: var(--ca-semantic-error);
	}
	.unread::before,
	.unread::after {
		height: 1px;
		background: var(--ca-semantic-error);
		opacity: 0.5;
	}
	.line {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		margin-top: 6px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.end {
		justify-content: flex-end;
	}
</style>
