<!--
	Every helper of the conversation, of its own engine or another: what each was given, how it stands and for how long.
	The newest first; pressing one opens it.
-->
<script lang="ts">
	import { Button, Popover } from "@codeatlasdev/ui";
	import { Bot } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import type { ChildItem } from "#lib/chat/model.ts";
	import { tickWhile } from "#lib/chat/tick.svelte.ts";
	import { childState, duration } from "#lib/chat/words.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		helpers,
		agent,
		onopen,
	}: {
		helpers: ChildItem[];
		/** The engine of a helper that names none: the conversation's own. */
		agent: string;
		onopen: (child: ChildItem) => void;
	} = $props();

	let open = $state(false);
	const alive = (c: ChildItem) => c.state === "running" || c.state === "waiting";
	const working = $derived(helpers.filter(alive).length);
	const clock = tickWhile(() => open && working > 0);
	const rows = $derived(helpers.toReversed().toSorted((a, b) => Number(alive(b)) - Number(alive(a))));
</script>

<Popover bind:open align="end" density="compact" class="chat-helpers">
	{#snippet triggerChild(props)}
		<Button {...props} size="sm" variant="ghost" tone="neutral">
			{#snippet leading()}<Bot size={13} />{/snippet}
			{m.project_chat_helpers()}
			<span class="count" data-working={working > 0 || undefined}>{working || helpers.length}</span>
		</Button>
	{/snippet}
	<ul>
		{#each rows as c (c.id)}
			<li>
				<button type="button" data-state={c.state} onclick={() => ((open = false), onopen(c))}>
					<AgentLogo agent={c.agent || agent} size={16} />
					<span class="words">
						<b>{c.name}</b>
						{#if c.title && c.title !== c.name}<span>{c.title}</span>{/if}
					</span>
					<span class="state">
						{childState(c.state)}
						<!-- One event only: how long it ran is not known. -->
						{#if (c.endedAt ?? clock.now) > c.startedAt}
							<small>{duration((c.endedAt ?? clock.now) - c.startedAt)}</small>
						{/if}
					</span>
				</button>
			</li>
		{/each}
	</ul>
</Popover>

<style>
	:global(.chat-helpers) {
		--ca-popover-max-width: min(420px, 92vw);
	}
	ul {
		display: flex;
		flex-direction: column;
		width: 380px;
		max-width: 100%;
		max-height: 60vh;
		margin: 0;
		padding: 0;
		box-sizing: border-box;
		overflow-y: auto;
		list-style: none;
	}
	button {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		padding: 8px 10px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		text-align: left;
		color: var(--ca-text-primary);
	}
	button:hover,
	button:focus-visible {
		background: var(--ca-action-hover);
	}
	.words {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
	}
	.words > * {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	b {
		font-weight: 600;
	}
	.words span,
	small,
	.state {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.state {
		display: flex;
		flex: none;
		flex-direction: column;
		align-items: flex-end;
		font-variant-numeric: tabular-nums;
	}
	[data-state="waiting"] .state {
		color: var(--ca-semantic-warning);
	}
	[data-state="failed"] .state {
		color: var(--ca-semantic-error);
	}
	.count {
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	.count[data-working] {
		color: var(--ca-brand-main);
	}
</style>
