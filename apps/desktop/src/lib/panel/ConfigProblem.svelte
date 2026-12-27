<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { CircleAlert, FileCog } from "@lucide/svelte";
	import { api, type Problem, type ProjectView } from "#lib/api.ts";
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { configSeek } from "./configSeek.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	/** A broken atlas.yaml: one plain sentence, a button that opens the file at the line, the raw errors on demand. */
	let { project }: { project: ProjectView } = $props();

	const space = useSpace();
	let found = $state<{ line: number | null; count: number; first: Problem | null }>({
		line: null,
		count: 1,
		first: null,
	});

	// The same loader that filled `project.error` says where; a new error text asks again.
	$effect(() => {
		void project.error;
		const id = project.id;
		void (async () => {
			const [{ text }, { problemLine }] = await Promise.all([
				api.configRead(id),
				import("./configProblem.ts"),
			]);
			const problems = await api.configValidate(id, text);
			if (problems.length)
				found = { line: problemLine(text, problems[0]), count: problems.length, first: problems[0] };
		})().catch(() => {
			// No line to point at: the sentence and the button to open the file stay.
		});
	});

	let sentence = $derived(
		found.line == null
			? m.panel_config_mistake()
			: found.count > 1
				? m.panel_config_lines({ count: found.count, line: found.line })
				: m.panel_config_line({ line: found.line }),
	);

	function open() {
		const w = space.worktree;
		if (!w) return;
		if (found.line != null) configSeek.value = { project: project.id, line: found.line };
		ws.reveal(w.id, (t) => t.kind === "config", { kind: "config", label: m.shell_commands_config() });
	}
</script>

<div class="broken" role="alert">
	<div class="head">
		<span class="icon"><CircleAlert size={20} /></span>
		<b>{sentence}</b>
		<Button size="sm" onclick={open}>
			{#snippet leading()}<FileCog size={13} />{/snippet}
			{found.line == null ? m.panel_config_open() : m.panel_config_open_line({ line: found.line })}
		</Button>
	</div>
	{#if found.first}
		<p class="said ca-selectable">
			{#if found.first.path}<span class="mono">{found.first.path}</span>:
			{/if}{found.first.message}
		</p>
	{/if}
	<details>
		<summary>{m.panel_config_what()}</summary>
		<pre class="mono ca-selectable">{project.error}</pre>
	</details>
</div>

<style>
	.broken {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 14px 16px;
		border-radius: 12px;
		background: color-mix(in oklab, var(--ca-semantic-error) 9%, var(--ca-surface-raised));
		box-shadow: 0 0 0 0.5px color-mix(in oklab, var(--ca-semantic-error) 45%, transparent);
		min-width: 0;
	}
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px 12px;
	}
	.icon {
		display: inline-flex;
		color: var(--ca-semantic-error);
	}
	b {
		flex: 1;
		min-width: 220px;
		font-size: 16px;
	}
	.said {
		margin: 0;
		font-size: 13px;
		overflow-wrap: anywhere;
	}
	summary {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	pre {
		margin: 6px 0 0;
		font-size: 11.5px;
		white-space: pre-wrap;
		word-break: break-word;
	}
</style>
