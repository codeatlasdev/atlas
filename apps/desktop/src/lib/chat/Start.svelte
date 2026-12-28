<!--
	A conversation with no messages yet, in the middle of the pane: who or where it is, and things to start from that the
	place knows to be true (the last conversation of the folder, what git says changed). Never an invented suggestion.
-->
<script lang="ts">
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { m } from "#lib/i18n/m.ts";

	export interface Starter {
		id: string;
		label: string;
		/** The fact behind it: "3 files changed", "yesterday". */
		detail?: string;
		onpick: () => void;
	}

	let {
		crewmate,
		project,
		offline = false,
		starters = [],
	}: {
		crewmate?: { seed: string; name: string; look?: unknown; detail?: string } | undefined;
		/** A project chat has no crewmate: the folder it works in. */
		project?: { name: string; detail?: string } | undefined;
		offline?: boolean | undefined;
		starters?: Starter[] | undefined;
	} = $props();

	const title = $derived(
		crewmate
			? offline
				? m.chat_presence_offline({ name: crewmate.name })
				: m.chat_presence_free({ name: crewmate.name })
			: project
				? m.chat_start_project({ name: project.name })
				: m.chat_log(),
	);
	const detail = $derived(crewmate?.detail ?? project?.detail);
</script>

<div class="start">
	<div class="head">
		{#if crewmate}
			<CrewmateFace
				seed={crewmate.seed}
				look={crewmate.look}
				state={offline ? "offline" : "idle"}
				size={96}
			/>
		{/if}
		<h2>{title}</h2>
		{#if detail}<p>{detail}</p>{/if}
	</div>
	{#if starters.length}
		<ul>
			{#each starters as starter (starter.id)}
				<li>
					<button type="button" onclick={starter.onpick}>
						<span>{starter.label}</span>
						{#if starter.detail}<small>{starter.detail}</small>{/if}
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</div>

<style>
	.start {
		display: flex;
		flex-direction: column;
		flex: 1;
		justify-content: center;
		align-items: center;
		gap: 20px;
		min-height: 0;
		overflow-y: auto;
		padding: 20px;
		text-align: center;
	}
	.head {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 6px;
		min-width: 0;
		max-width: 100%;
	}
	h2 {
		margin: 0;
		font-size: 24px;
		letter-spacing: -0.01em;
		line-height: 1.3;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	p {
		margin: 0;
		font-size: 12.5px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	ul {
		display: flex;
		flex-direction: column;
		gap: 6px;
		width: 100%;
		max-width: 440px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	button {
		display: flex;
		flex-direction: column;
		width: 100%;
		padding: 10px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 12px;
		background: var(--ca-surface-raised);
		font: inherit;
		font-size: 13px;
		text-align: left;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
		cursor: default;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	small {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
