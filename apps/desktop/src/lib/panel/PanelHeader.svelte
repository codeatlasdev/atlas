<script lang="ts">
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { Network } from "@lucide/svelte";
	import { Spinner } from "@codeatlasdev/ui";
	import type { ProjectView } from "#lib/api.ts";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import type { Live } from "#lib/stores/projects.svelte.ts";
	import { stateLabel } from "./stateLabel.ts";
	import { m } from "#lib/i18n/m.ts";

	/** Which project this is, and the operation or tunnel in flight. */
	let { project, live }: { project: ProjectView; live: Live | undefined } = $props();

	const space = useSpace();
</script>

<div class="title">
	<ProjectIcon id={project.parent ?? project.id} size={22} />
	<h1>{project.parent ? (space.worktree?.name ?? project.name) : project.name}</h1>
	{#if project.branch}<span class="branch mono">{project.branch}</span>{/if}
</div>

{#if live?.tunnel || live?.operation}
	<div class="strip">
		{#if live?.operation}
			<div class="op">
				<Spinner size={13} />
				<b>{live.operation.label}</b>
				<span class="mono detail">{live.operation.detail}</span>
			</div>
		{/if}
		{#if live?.tunnel}
			<div class="op">
				<Network size={13} />
				{m.panel_header_tunnel_state({ state: stateLabel(live.tunnel.state) })}
				<span class="mono detail">
					:{live.tunnel.local_port} → {live.tunnel.ssh_host}{live.tunnel.remote
						? `:${live.tunnel.remote}`
						: ""}
				</span>
			</div>
		{/if}
	</div>
{/if}

<style>
	.title {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		margin-bottom: -8px;
	}
	h1 {
		margin: 0;
		font-size: 14px;
		font-weight: 650;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--space-accent-text, var(--ca-text-primary));
	}
	.branch {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.strip {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
	.op {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		padding: 6px 12px;
		border-radius: 8px;
		font-size: 12px;
		background: color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 10%, transparent);
		box-shadow: inset 0 0 0 0.5px
			color-mix(in oklab, var(--space-accent, var(--ca-brand-main)) 30%, transparent);
	}
	.detail {
		color: var(--ca-text-secondary);
		max-width: 420px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
