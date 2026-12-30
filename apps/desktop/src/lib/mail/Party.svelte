<!-- One end of a message: the agent's engine and name, and its computer when not this one. A press goes to it. -->
<script lang="ts">
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { goTo, tabOf } from "./go.ts";
	import type { AgentName } from "./types.ts";
	import { engineOf, splitName } from "./view.ts";

	let { name, tab, here }: { name: AgentName; tab?: string | undefined; here?: string | undefined } =
		$props();

	const person = $derived(name === "person");
	const parts = $derived(splitName(name));
	/** This conversation's own end: nowhere to go. */
	const self = $derived(!!here && tab === here);
	const to = $derived(person || self ? undefined : tabOf(name, tab));
	const away = $derived(
		!!parts.computer && computers.list.find((c) => c.name === parts.computer)?.link === "away",
	);
</script>

{#snippet inside()}
	{#if person}
		<b>{m.mail_you()}</b>
	{:else}
		<AgentLogo agent={engineOf(name)} size={14} />
		<!-- A crewmate has no worktree: its name alone. -->
		<b>{parts.worktree ? `${parts.worktree}/` : ""}{parts.agent}</b>
		{#if parts.computer}<span class="machine" class:away>@{parts.computer}</span>{/if}
	{/if}
{/snippet}

{#if to}
	<button type="button" class="party go" onclick={() => goTo(to)} title={m.mail_go_to({ name })}>
		{@render inside()}
	</button>
{:else}
	<span class="party" class:self title={name}>{@render inside()}</span>
{/if}

<style>
	.party {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		flex: 0 1 auto;
		min-width: 0;
		padding: 0 4px;
		border: 0;
		border-radius: 5px;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		line-height: 20px;
		white-space: nowrap;
	}
	b {
		font-weight: 600;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.self b {
		font-weight: 450;
		color: var(--ca-text-secondary);
	}
	/* The logo sits on the middle of the capitals, not of the line. */
	.party :global(img),
	.party :global(svg) {
		position: relative;
		top: 0.5px;
	}
	.go {
		text-decoration: underline;
		text-decoration-color: var(--ca-outline-default);
		text-underline-offset: 3px;
	}
	.go:hover {
		background: var(--ca-action-hover);
	}
	.machine {
		color: var(--ca-text-secondary);
		font-size: 0.9em;
		flex: none;
	}
	.away {
		color: var(--ca-semantic-error);
	}
</style>
