<script lang="ts">
	/** One piece of work: who is on it, what it is, what it is doing now, where it runs and since when. */
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import type { Row } from "#lib/place/rows.ts";

	let {
		row,
		where,
		age,
		quiet = false,
		onopen,
	}: {
		row: Row;
		where: string;
		age: string;
		/** A row of what is next or done: one line, no live line. */
		quiet?: boolean;
		onopen: () => void;
	} = $props();

	const mate = $derived(row.kind === "crew" ? row.mate : null);
	const face = $derived(
		mate && crewFace(mate.hostKey, mate.crewmate, crewPresence(mate.hostKey, mate.crewmate).presence),
	);
</script>

<button class="row" class:quiet onclick={onopen}>
	<span class="who" aria-hidden="true">
		{#if mate && face}
			<CrewmateFace
				seed={mate.crewmate.id}
				look={mate.crewmate.look}
				state={face.state}
				size={quiet ? 20 : 30}
			/>
		{:else}
			<AgentLogo
				agent={row.kind === "agent" ? row.agent.agent : row.kind === "session" ? row.entry.agent : ""}
				size={quiet ? 14 : 18}
			/>
		{/if}
	</span>
	<span class="what">
		<span class="title">{row.title || (mate ? mate.crewmate.name : "")}</span>
		{#if !quiet && row.line}<span class="line">{row.line}</span>{/if}
	</span>
	<span class="where">{mate ? `${mate.crewmate.name} · ${where}` : where}</span>
	<span class="age">{age}</span>
</button>

<style>
	.row {
		display: grid;
		grid-template-columns: 32px minmax(0, 1fr) minmax(0, max-content) 3.5em;
		align-items: center;
		gap: 12px;
		width: 100%;
		min-height: 52px;
		padding: 6px 10px;
		border: 0;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		background: none;
		font: inherit;
		color: inherit;
		text-align: left;
	}
	.row.quiet {
		grid-template-columns: 24px minmax(0, 1fr) minmax(0, max-content) 3.5em;
		min-height: 34px;
		padding-block: 2px;
	}
	.row:hover {
		background: var(--ca-action-hover);
	}
	.row:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
		outline-offset: -2px;
	}
	.who {
		display: grid;
		place-items: center;
	}
	.what {
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
	}
	.title,
	.line,
	.where {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.title {
		font-size: 13.5px;
		font-weight: 600;
	}
	.quiet .title {
		font-size: 13px;
		font-weight: 500;
	}
	.line {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.where,
	.age {
		font-size: 12px;
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
	}
	.where {
		max-width: 220px;
	}
	.age {
		text-align: end;
	}
</style>
