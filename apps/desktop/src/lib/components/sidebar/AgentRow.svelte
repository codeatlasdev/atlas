<script lang="ts">
	/** An agent that works in the project, wherever its tab is: one click goes to it. */
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { isShown, showAgent, type OpenAgent } from "#lib/stores/openAgents.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import "#lib/shell/side/side.css";

	let { a }: { a: OpenAgent } = $props();

	const w = $derived(ws.worktree(a.at));
	const on = $derived(isShown(a.tab));
</script>

<button
	class="item nested side-row agent"
	data-on={on || undefined}
	aria-current={on ? "true" : undefined}
	style:--side-accent={shell.accent(a.repoId)}
	title={a.said ? `${a.name}\n${a.said}` : a.name}
	onclick={() => showAgent(a.tab)}
>
	<AgentGlyph state={a.state} />
	<AgentLogo agent={a.agent} size={13} />
	<span class="name">{a.name}</span>
	{#if w && !w.isMain}<small class="at">{w.name}</small>{/if}
</button>

<style>
	.agent {
		border: 0;
		background: none;
		font-family: inherit;
		text-align: left;
		/* The list's own gap is for a name after its glyph; here the logo sits between them. */
		gap: 7px;
	}
	/* Where it works helps, but the name comes first. */
	.at {
		flex: 0 1 auto;
		min-width: 0;
		max-width: 38%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 10.5px;
		color: var(--ca-text-secondary);
	}
</style>
