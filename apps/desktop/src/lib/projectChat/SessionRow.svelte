<!-- One session of the list: whose engine, what it is about, and where it is now or when it last moved. -->
<script lang="ts">
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { agentStateLabel } from "#lib/agentState.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { ago } from "#lib/components/sidebar/discovery.ts";
	import { m } from "#lib/i18n/m.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { Session } from "./sessions.ts";

	let { s, folder = true }: { s: Session; folder?: boolean } = $props();

	const engine = $derived(builtinAgent(s.agent)?.label ?? s.agent);
	const place = $derived(
		ws.doc.worktrees.find((w) => !w.hostId && w.path === s.cwd)?.name ??
			s.cwd.replace(/\/$/, "").split("/").pop(),
	);
	const facts = $derived(
		[
			s.open ? agentStateLabel(s.open.state) : ago(s.updated_ms / 1000),
			s.open?.in === "terminal" && m.project_chat_session_terminal(),
			folder && place,
			s.outside && m.project_chat_session_outside(),
			s.folder_gone && m.project_chat_session_gone(),
		].filter(Boolean),
	);
</script>

<span class="logo" title={engine}><AgentLogo agent={s.agent} size={16} /></span>
<span class="what">
	<span class="title">{s.title ?? engine}</span>
	<small>
		{#if s.open}<AgentGlyph state={s.open.state as "working"} />{/if}
		<span class="facts">{facts.join(" · ")}</span>
	</small>
</span>

<style>
	.logo {
		display: grid;
		flex: none;
	}
	.what {
		display: flex;
		flex: 1;
		flex-direction: column;
		gap: 1px;
		min-width: 0;
		text-align: left;
	}
	.title,
	.facts {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.title {
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	small {
		display: flex;
		align-items: center;
		gap: 4px;
		min-width: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
