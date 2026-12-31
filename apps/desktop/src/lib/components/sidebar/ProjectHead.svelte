<script lang="ts">
	import Lazy from "#lib/components/Lazy.svelte";
	/**
	 * A project: its icon, name, live status. The open one's name is the door to its page.
	 */
	import { ChevronRight, Ellipsis, Pin, Plus } from "@lucide/svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { health, store } from "#lib/stores/projects.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import RowMenu from "./RowMenu.svelte";
	import { sidebar } from "./state.svelte.ts";
	import "#lib/shell/side/side.css";
	import { twinHint } from "./model.ts";
	import type { ProjectView } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";

	let { r, active, onAgent }: { r: ProjectView; active: boolean; onAgent?: (worktreeId: string) => void } =
		$props();

	const live = $derived(store.live[r.id]);
	const twin = $derived(twinHint(r, store.projects));
	const kids = $derived(sidebar.kids(r.id));
	const w = $derived(ws.worktree(r.id));
	const up = $derived(live?.services.filter((s) => s.state === "running").length ?? 0);
	const open = $derived(!!sidebar.openRepos[r.id]);
	/** The "+" inside the row is its own control: it never opens the project. */
	const fromAdd = (e: Event) => e.target instanceof Element && !!e.target.closest(".add");
	/** The `…` button: right-click on the row opens the same menu through it. */
	let menuTrigger: HTMLButtonElement | undefined = $state();

	/** The open project's name is its page; another project is switched to, as always. */
	const page = $derived(active && ws.view === "project");
	function activate() {
		if (active && !r.missing) ws.view = "project";
		else shell.switchTo(r.id);
	}
</script>

<div
	class="project side-row"
	data-on={page || undefined}
	class:current={active}
	class:missing={!!r.missing}
	title={r.missing ? m.sidebar_not_found_at({ root: r.root }) : undefined}
	class:selected={page}
	class:unread={w?.unread}
	style:--side-accent={shell.accent(r.id)}
	role="button"
	tabindex="0"
	aria-current={page ? "page" : undefined}
	aria-label={active ? r.name : m.sidebar_project_head_open({ name: r.name })}
	oncontextmenu={(e) => {
		e.preventDefault();
		if (!fromMenu(e)) menuTrigger?.click();
	}}
	onmouseenter={() => (sidebar.hovered = r.id)}
	onmouseleave={() => sidebar.hovered === r.id && (sidebar.hovered = null)}
	onclick={(e) => fromMenu(e) || fromAdd(e) || activate()}
	onkeydown={(e) =>
		e.key === "Enter" && !fromMenu(e) && !fromAdd(e) && e.target === e.currentTarget && activate()}
>
	{#if !active && kids.length}
		<button
			class="twist"
			aria-label={open
				? m.sidebar_project_head_hide_worktrees({ name: r.name })
				: m.sidebar_project_head_show_worktrees({ name: r.name })}
			aria-expanded={open}
			onclick={(e) => {
				e.stopPropagation();
				sidebar.openRepos[r.id] = !open;
			}}
		>
			<ChevronRight size={11} class="chev {open ? 'open' : ''}" />
		</button>
	{:else}
		<span class="twist" aria-hidden="true"></span>
	{/if}
	<span class="ico">
		<ProjectIcon id={r.id} size={20} />
		<Lazy load={() => import("#lib/shell/Signs.svelte")} props={{ id: r.id, size: 20 }} />
		<i
			class="dot {r.missing ? 'off' : health(r, live)}"
			class:pulse={r.running}
			title={r.running ? m.sidebar_project_head_running() : m.sidebar_project_head_stopped()}
		></i>
	</span>
	<span class="pname">
		{r.name}{#if twin}<small class="twin">{twin}</small>{/if}
	</span>
	{#if r.missing}<span class="gone">
			{r.missing === "unreadable" ? m.sidebar_unreadable() : m.sidebar_not_found()}
		</span>{/if}
	{#if computers.elsewhere(r.computer)}<Lazy
			load={() => import("#lib/computers/ComputerTag.svelte")}
			props={{ id: r.computer }}
		/>
	{:else if r.host}<span class="chip">{r.host.replace(/^ssh:/, "")}</span>{/if}
	{#if r.pinned}<Pin size={10} class="pin" />{/if}
	<span class="meta">
		{#if r.running}<span class="count">{up}/{live?.services.length || r.services_total}</span>{/if}
		{#if !active && kids.length}<span class="count">
				{m.sidebar_project_head_worktrees({ count: kids.length + 1 })}
			</span>{/if}
	</span>
	{#if !active && !r.missing && r.kind !== "folder"}
		<button
			class="hover-btn"
			aria-label={m.sidebar_project_head_new_worktree()}
			title="{m.sidebar_project_head_new_worktree()} · {m.sidebar_project_head_worktree_hint()}"
			onclick={(e) => {
				e.stopPropagation();
				worktrees.newDialog = { open: true, repoId: r.id };
			}}
		>
			<Plus size={13} />
		</button>
	{/if}
	<RowMore label={m.shell_project_header_project_menu()} class="hover-btn" bind:el={menuTrigger}>
		{#snippet icon()}<Ellipsis size={13} />{/snippet}
		<RowMenu p={r} {w} {onAgent} />
	</RowMore>
	{#if active && !r.missing}
		<!-- Last: the "…" that appears with the pointer must not push it from under it. -->
		<!-- The open project's one "+", always there. -->
		<span class="add">
			<!-- The menu loads after the first screen; the same button stands there meanwhile, so nothing moves. -->
			<Lazy load={() => import("#lib/place/AddMenu.svelte")} props={{ project: r }}>
				{#snippet pending()}<span class="plus main" aria-hidden="true"><Plus size={13} /></span>{/snippet}
			</Lazy>
		</span>
	{/if}
</div>

<style>
	/* A project row: icon tile (with its live status dot), name, services count. */
	.project {
		display: flex;
		flex: none;
		align-items: center;
		gap: 6px;
		height: 32px;
		margin-top: 2px;
		padding: 0 4px 0 2px;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.project:hover {
		color: var(--ca-text-primary);
	}
	.add {
		display: inline-flex;
		flex: none;
	}
	/* The size is said here too: the menu's own styles arrive with its code. */
	.add :global(.plus.main) {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 22px;
		height: 22px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: var(--ca-vibrancy-fill);
	}
	.project.current {
		color: var(--ca-text-primary);
		margin-top: 6px;
	}
	.project.unread .pname {
		font-weight: 750;
	}
	/* Gone from disk: dimmed, still selectable so its recovery view can open. */
	.project.missing .pname,
	.project.missing .ico {
		opacity: 0.5;
	}
	.gone {
		flex: none;
		font-size: 10px;
		padding: 0 5px;
		border-radius: 4px;
		white-space: nowrap;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
	}
	.twist {
		display: inline-grid;
		place-items: center;
		flex: none;
		width: 14px;
		height: 20px;
		padding: 0;
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
	}
	.ico {
		position: relative;
		display: inline-flex;
		flex: none;
	}
	/* Status sits on the tile's corner, ringed with the surface so it reads on any icon. */
	.ico .dot {
		position: absolute;
		right: -3px;
		bottom: -3px;
		width: 9px;
		height: 9px;
		box-shadow: 0 0 0 2px var(--ca-surface-base);
	}
	/* A healthy stack is a settled state: a still ring, no loop (an infinite animation keeps WebKitGTK compositing at 60 fps). */
	.ico .dot.pulse.ok::after {
		inset: -3px;
		background: none;
		border: 3px solid color-mix(in oklab, var(--dot-ok) 28%, transparent);
	}
	.pname {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.twin {
		margin-left: 6px;
		font-size: 10.5px;
		font-weight: 400;
		color: var(--ca-text-secondary);
	}
	.meta {
		display: inline-flex;
		gap: 6px;
	}
	.project:hover .meta,
	.project:focus-within .meta {
		display: none;
	}
	.project:hover :global(.hover-btn),
	.project:focus-within :global(.hover-btn),
	/* An open menu is anchored here: hidden, the menu is placed against nothing, partly outside the window (#1531). */
	.project :global(.hover-btn[aria-expanded="true"]) {
		display: inline-flex;
	}
	.project :global(.chev) {
		transition: transform var(--dur-fast) var(--ease);
	}
	.project :global(.chev.open) {
		transform: rotate(90deg);
	}
</style>
