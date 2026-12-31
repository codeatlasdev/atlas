<script lang="ts">
	import Lazy from "#lib/components/Lazy.svelte";
	import { computers } from "#lib/computers/computers.svelte.ts";
	/** One worktree of a project: agent glyph, name/branch, linked PR, services count, menu. */
	import { primaryKey } from "#lib/keys.ts";
	import { Ellipsis, GitBranch, Pin } from "@lucide/svelte";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { pr, rollup } from "#lib/stores/pr.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import RowMenu from "./RowMenu.svelte";
	import { hasNamedUrls } from "#lib/panel/namedUrls.ts";
	import { prChip, strongest, branchHint } from "./model.ts";
	import { sidebar } from "./state.svelte.ts";
	import "#lib/shell/side/side.css";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { Spinner } from "@codeatlasdev/ui";
	import type { ProjectView } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		p,
		onAgent,
		agentShown = false,
	}: {
		p: ProjectView;
		onAgent?: (worktreeId: string) => void;
		/** The tab on screen is an agent's: its own row is the one marked. */
		agentShown?: boolean;
	} = $props();

	const w = $derived(ws.worktree(p.id));
	const live = $derived(store.live[p.id]);
	const shifted = $derived(
		p.port_offset && !(!p.host && hasNamedUrls(live?.services, store.configs[p.id]?.services)),
	);
	const up = $derived(live?.services.filter((s) => s.state === "running").length ?? 0);
	/** Strongest state among the agents working in this worktree. */
	const glyph = $derived(
		strongest(
			ws.doc.tabs
				// Where each agent works, not the worktree its tab happens to sit in (#1439).
				.filter((t) => t.agent && (agents.place(t).worktreeId ?? t.worktreeId) === p.id)
				.map((t) => agents.status[t.id]?.state ?? "idle"),
		),
	);
	const label = $derived(p.parent ? (w?.name ?? p.root.split("/").pop()) : m.sidebar_worktree_row_main());
	const branch = $derived(branchHint(p.branch, label ?? ""));
	/** The selected row paints with its space's accent, which it carries itself: on `.app` it would restyle the chrome (#452). */
	const active = $derived(ws.view === "worktree" && store.selected === p.id && !agentShown);

	/** The `…` button: right-click on the row opens the same menu through it. */
	let menuTrigger: HTMLButtonElement | undefined = $state();

	function select(e: MouseEvent) {
		if (primaryKey(e)) {
			sidebar.multi[p.id] = !sidebar.multi[p.id];
			return;
		}
		sidebar.multi = {};
		shell.select(p.id);
	}
</script>

{#if sidebar.matches(p, w)}
	<div
		class="item nested side-row"
		class:active
		data-on={active || undefined}
		style:--side-accent={active ? shell.accent(p.parent ?? p.id) : undefined}
		style:--space-accent={active ? shell.accent(p.parent ?? p.id) : undefined}
		class:multi={sidebar.multi[p.id]}
		class:unread={w?.unread}
		class:main={!p.parent}
		class:missing={!!p.missing}
		title={p.missing ? m.sidebar_not_found_at({ root: p.root }) : undefined}
		role="button"
		tabindex="0"
		aria-current={active ? "true" : undefined}
		oncontextmenu={(e) => {
			e.preventDefault();
			if (!fromMenu(e)) menuTrigger?.click();
		}}
		onmouseenter={() => (sidebar.hovered = p.id)}
		onmouseleave={() => sidebar.hovered === p.id && (sidebar.hovered = null)}
		onclick={(e) => fromMenu(e) || select(e)}
		onkeydown={(e) =>
			e.key === "Enter" && !fromMenu(e) && e.target === e.currentTarget && (store.selected = p.id)}
	>
		{#if worktrees.removing[p.id]}<span
				class="glyph"
				role="status"
				aria-label={m.sidebar_worktree_row_deleting()}
			>
				<Spinner size={11} />
			</span>{:else if glyph}<AgentGlyph state={glyph} />{:else}<span class="glyph">
				<GitBranch size={11} />
			</span>{/if}
		<span class="name">
			{label}
			{#if branch}<small class="branch">{branch}</small>{/if}
		</span>
		{#if computers.elsewhere(p.computer)}<Lazy
				load={() => import("#lib/computers/ComputerTag.svelte")}
				props={{ id: p.computer }}
			/>{/if}
		{#if w?.linkedPr}
			{@const v = pr.views[p.id]}
			<span class="chip" class:bad={v && rollup(v) === "failed"}>
				{prChip(w.linkedPr, v?.state)}
			</span>
		{/if}
		{#if p.missing}<span class="chip">
				{p.missing === "unreadable" ? m.sidebar_unreadable() : m.sidebar_not_found()}
			</span>{/if}
		{#if shifted && p.running}
			{@const ports = m.sidebar_worktree_row_ports({ offset: p.port_offset })}
			<span class="chip" role="img" aria-label={ports} title={ports}>+{p.port_offset}</span>
		{/if}
		{#if p.parent && p.pinned}<Pin size={11} class="pin" />{/if}
		<span class="meta">
			{#if p.running}<span class="count">{up}/{live?.services.length || p.services_total}</span>{/if}
		</span>
		<RowMore label={m.sidebar_worktree_row_worktree_menu()} class="hover-btn" bind:el={menuTrigger}>
			{#snippet icon()}<Ellipsis size={13} />{/snippet}
			<RowMenu {p} {w} {onAgent} />
		</RowMore>
	</div>
{/if}

<style>
	.item.nested {
		margin-left: 22px;
		height: 28px;
	}
	.item.unread .name {
		font-weight: 750;
	}
	.item.missing .name,
	.item.missing .glyph {
		opacity: 0.5;
	}
	.item.multi {
		box-shadow: inset 0 0 0 1px var(--ca-brand-main);
	}
	.item :global(.pin) {
		color: var(--ca-text-secondary);
	}
	.item:hover :global(.hover-btn),
	.item:focus-within :global(.hover-btn),
	/* An open menu is anchored here: hidden, the menu is placed against nothing, partly outside the window (#1531). */
	.item :global(.hover-btn[aria-expanded="true"]) {
		display: inline-flex;
	}
	.item:hover .meta,
	.item:focus-within .meta {
		display: none;
	}
	.branch {
		margin-left: 6px;
		font-size: 10.5px;
		font-weight: 400;
		color: var(--ca-text-secondary);
	}
	.chip.bad {
		background: color-mix(in oklab, var(--ca-semantic-error) 20%, transparent);
		color: var(--ca-semantic-error);
	}
</style>
