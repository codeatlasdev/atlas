<!--
	"Working · N" across every crewmate of every crew server: who is working right now and what each is in the middle of
	(the call that runs, from the run events), plus a chip with how many things wait for a person. It is the answer to
	"what is my crew doing", and the way to the attention list.
-->
<script lang="ts">
	import { ChevronDown, ChevronRight } from "@lucide/svelte";
	import { showView } from "#lib/crew/crewViews.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	/** Rows listed before "N more". */
	const MAX_ROWS = 4;
	let open = $state(false);
	const working = $derived(crew.working);
	/** What the Needs you view lists and the board's column holds: one list, one count. */
	const waiting = $derived(crew.attentionEntries.filter((x) => x.entry.ready !== 0).length);

	function openCrewmate(hostKey: string, id: string) {
		void crewNav.openChat(hostKey, id);
	}
</script>

{#if working.length > 0 || waiting > 0}
	<div class="strip" role="region" aria-label={m.crew_run_working_group()}>
		<div class="bar">
			{#if working.length > 0}
				<button
					class="head"
					aria-expanded={open}
					aria-label={m.crew_run_working_expand()}
					onclick={() => (open = !open)}
				>
					<span class="dot" aria-hidden="true"></span>
					<span class="label">{m.crew_run_working_label({ count: working.length })}</span>
					{#if open}<ChevronDown size={13} aria-hidden="true" />{:else}<ChevronRight
							size={13}
							aria-hidden="true"
						/>{/if}
				</button>
			{/if}
			{#if waiting > 0}
				<button class="needs" onclick={() => showView("attention")}>
					{m.crew_run_needs_you_count({ count: waiting })}
				</button>
			{/if}
		</div>
		{#if open && working.length > 0}
			<ul>
				{#each working.slice(0, MAX_ROWS) as w (w.hostKey + ":" + w.crewmate.id)}
					<li>
						<button
							class="row"
							aria-label={m.crew_run_working_open({ name: w.crewmate.name })}
							onclick={() => openCrewmate(w.hostKey, w.crewmate.id)}
						>
							<span class="name">{w.crewmate.name}</span>
							<span class="activity">
								{#if w.row}
									<code>{w.row.tool}</code>
									{w.row.summary ?? ""}
								{:else}
									{m.crew_chat_setup_conversation_thinking()}
								{/if}
							</span>
						</button>
					</li>
				{/each}
			</ul>
			{#if working.length > MAX_ROWS}
				<div class="more">{m.crew_run_working_more({ count: working.length - MAX_ROWS })}</div>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.strip {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 6px 16px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		font-size: 12.5px;
		z-index: 1;
	}
	.bar {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	button {
		all: unset;
		cursor: pointer;
		color: var(--ca-text-secondary);
	}
	button:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
		border-radius: 6px;
	}
	.head {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-brand-main);
		animation: pulse 1.4s ease-in-out infinite;
	}
	@keyframes pulse {
		50% {
			opacity: 0.35;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.dot {
			animation: none;
		}
	}
	.needs {
		margin-left: auto;
		padding: 1px 8px;
		border-radius: 10px;
		font-weight: 600;
		color: var(--ca-semantic-error, #e03131);
		background: color-mix(in oklab, var(--ca-semantic-error, #e03131) 12%, transparent);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.row {
		display: flex;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 2px 0;
	}
	.row:hover .name {
		text-decoration: underline;
	}
	.name {
		flex: none;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.activity {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.more {
		color: var(--ca-text-secondary);
	}
</style>
