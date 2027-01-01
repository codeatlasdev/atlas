<script lang="ts">
	/**
	 * FirstTasks: what a crewmate with no conversation yet says, over its message box: who it is, what it is for, and
	 * three ways to start. A press sends those words as the first task through the composer's own send path; anything
	 * else is written in the box. Shown only while the crewmate has no task and nothing on its way.
	 */
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import { projectName } from "#lib/crew/projectRef.ts";
	import { startersFor } from "./starters.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, chat }: { crewmate: Crewmate; chat: ChatState } = $props();

	const role = $derived(crewmate.role.trim());
	const starters = $derived(startersFor(role, projectName(crewmate.project), !!crewmate.from_chat));

	function pick(text: string) {
		// The list goes away once the message is on the thread; a second click before then must not send it again.
		if (chat.pending.length > 0) return;
		void chat.sendNow(text);
	}
</script>

<div class="first-tasks">
	<span aria-hidden="true">
		<CrewmateFace seed={crewmate.id} look={crewmate.look} state="idle" size={88} track lively />
	</span>
	<h2>{m.crew_conv_hello({ name: crewmate.name })}</h2>
	<p>
		{#if crewmate.from_chat}
			{m.crew_conv_knows()}
		{:else}
			{#if role}{m.crew_conv_my_job({ role })}<br />{/if}
			{m.crew_conv_intro()}
		{/if}
	</p>
	<div class="ways" role="group" aria-label={m.crew_conv_starters_label()}>
		{#each starters as text (text)}
			<button class="starter" onclick={() => pick(text)}>{text}</button>
		{/each}
	</div>
</div>

<style>
	.first-tasks {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 8px;
		box-sizing: border-box;
		min-height: 100%;
		justify-content: center;
		padding-bottom: 24px;
		text-align: center;
	}
	h2 {
		margin: 8px 0 0;
		font-size: 24px;
		font-weight: 600;
		letter-spacing: -0.015em;
		line-height: 1.3;
	}
	p {
		margin: 0;
		max-width: 520px;
		text-wrap: wrap;
		font-size: 14px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.ways {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 8px;
		max-width: 640px;
		margin-top: 12px;
	}
	.starter {
		max-width: 100%;
		padding: 8px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 13px;
		line-height: 1.4;
		overflow-wrap: anywhere;
		transition: background 120ms ease-out;
	}
	.starter:hover {
		background: var(--ca-action-hover);
	}
</style>
