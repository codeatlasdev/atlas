<!--
	A conversation with no messages yet, in the middle of the pane: who or where it is, and things to start from that the
	place knows to be true (a failed service, what git says, the last conversation). Never an invented suggestion.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { ShieldCheck } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { m } from "#lib/i18n/m.ts";
	import StartFacts, { type Fact } from "./StartFacts.svelte";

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
		project?:
			| {
					name: string;
					detail?: string | undefined;
					facts?: Fact[];
					/** The last conversations, to go on with one instead. */
					recent?: Snippet | undefined;
					/** Nothing true to show: say once what the box takes. */
					quiet?: boolean;
					/** The permission mode and what it means, before the first message. */
					rules?: { name: string; meaning: string } | undefined;
			  }
			| undefined;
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
	{#if project?.rules}
		<p class="rules">
			<ShieldCheck size={13} aria-hidden="true" />
			<span><b>{project.rules.name}.</b> {project.rules.meaning}</span>
		</p>
	{/if}
	{#if project?.facts?.length}
		<StartFacts facts={project.facts} />
	{:else if project?.quiet}
		<p class="hint">{m.chat_start_hint()}</p>
	{/if}
	{@render project?.recent?.()}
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
		align-items: center;
		gap: 20px;
		min-height: 0;
		overflow-y: auto;
		padding: 20px;
		text-align: center;
	}
	/* From a fixed height down, not centred: what is known later comes under the title and moves nothing. */
	.start::before {
		content: "";
		flex: none;
		height: 16%;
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
	.rules {
		display: flex;
		align-items: flex-start;
		gap: 6px;
		max-width: 560px;
		text-align: left;
	}
	.rules :global(svg) {
		flex: none;
		margin-top: 3.5px;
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
