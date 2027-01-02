<script lang="ts">
	import { useSpace } from "#lib/shell/spaceCtx.ts";
	import { ChevronLeft, ChevronRight, GitBranch } from "@lucide/svelte";
	import { goProject } from "#lib/place/go.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { tabName } from "#lib/stores/tabName.ts";
	import { openBranchPicker } from "#lib/stores/branch.svelte.ts";
	import Tip from "#lib/components/Tip.svelte";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import { m } from "#lib/i18n/m.ts";

	/**
	 * Where you are: `Project › tab`, with the branch the tab works on, plus back/forward over the visits. A worktree is
	 * not a place to be in: its branch says enough, and opens the branch picker.
	 */
	const space = useSpace();
	const w = $derived(space.worktree);
	const tab = $derived(w ? ws.focusedTab(w.id) : undefined);
	const tabTitle = $derived(tab ? tabName(tab) : "");
	const spaceName = $derived(shell.active?.name ?? "");

	/** "Back to Logs" / "Forward to shop › Terminal": says where the arrow goes. */
	function where(delta: 1 | -1): string {
		const bare = delta < 0 ? m.common_action_back() : m.shell_chrome_crumbs_forward();
		const v = shell.target(delta);
		if (!v) return bare;
		if (v.page) {
			const place = v.page.name();
			if (!place) return bare;
			return delta < 0
				? m.shell_chrome_crumbs_back_to({ place })
				: m.shell_chrome_crumbs_forward_to({ place });
		}
		const t = v.tabId ? ws.tab(v.tabId) : undefined;
		const tl = t ? tabName(t) : "";
		const project = store.projects.find((p) => p.id === ws.home(v.worktreeId))?.name ?? "";
		const same = !!w && ws.home(v.worktreeId) === ws.home(w.id);
		const label = same ? tl || project : [project, tl].filter(Boolean).join(" › ");
		if (!label) return bare;
		return delta < 0
			? m.shell_chrome_crumbs_back_to({ place: label })
			: m.shell_chrome_crumbs_forward_to({ place: label });
	}
	const hasHistory = $derived(shell.canGo(-1) || shell.canGo(1));
</script>

<nav class="crumbs" aria-label={m.shell_chrome_crumbs_location()} data-tour="breadcrumb">
	{#if hasHistory}<span class="nav">
			<Tip label={where(-1)} command="shell::Back">
				{#snippet child(props)}
					<button {...props} aria-label={where(-1)} disabled={!shell.canGo(-1)} onclick={() => shell.go(-1)}>
						<ChevronLeft size={14} />
					</button>
				{/snippet}
			</Tip>
			<Tip label={where(1)} command="shell::Forward">
				{#snippet child(props)}
					<button {...props} aria-label={where(1)} disabled={!shell.canGo(1)} onclick={() => shell.go(1)}>
						<ChevronRight size={14} />
					</button>
				{/snippet}
			</Tip>
		</span>{/if}
	{#if shell.active}
		<button class="seg space" title={spaceName} onclick={goProject} style:--c={shell.accent(shell.active.id)}>
			<ProjectIcon id={shell.active.id} size={16} /><span class="label">{spaceName}</span>
		</button>
	{/if}
	{#if w?.branch && store.current && !w.plain}
		<Tip label={m.shell_chrome_crumbs_switch_branch()} command="git::Branch">
			{#snippet child(props)}
				<button
					{...props}
					class="seg branch"
					aria-label={m.shell_chrome_crumbs_branch_label({ branch: w.branch })}
					onclick={openBranchPicker}
				>
					<GitBranch size={12} /><span class="label mono">{w.branch}</span>
				</button>
			{/snippet}
		</Tip>
	{/if}
	{#if tab}
		<ChevronRight size={11} class="sep tab-sep" />
		<span class="seg last" aria-current="page"><span class="label">{tabTitle}</span></span>
	{/if}
</nav>

<style>
	.crumbs {
		display: flex;
		align-items: center;
		gap: 2px;
		min-width: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.nav {
		display: inline-flex;
		flex: none;
		margin-right: 4px;
	}
	.nav button {
		display: inline-grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: inherit;
		transition: background var(--dur-fast) var(--ease);
	}
	.nav button:hover:not(:disabled) {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.nav button:disabled {
		color: var(--ca-text-disabled);
	}
	.crumbs :global(.sep) {
		flex: none;
		color: var(--ca-text-disabled);
	}
	.seg {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		height: 24px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		color: inherit;
		white-space: nowrap;
	}
	.seg .label {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	/* Truncation order when the window narrows: the tab first, then the branch, the space last. */
	.seg.space {
		flex: 0 1 auto;
		max-width: 180px;
	}
	.seg.branch {
		flex: 0 3 auto;
		max-width: 200px;
		font-size: 11.5px;
	}
	.seg.last {
		flex: 0 4 auto;
		max-width: 260px;
	}
	button.seg {
		transition:
			background var(--dur-fast) var(--ease),
			color var(--dur-fast) var(--ease);
	}
	button.seg:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	.seg.last {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	/* A narrow header (a window under about 1170 px) drops the tab and the branch, which the tab strip and the panel already name,
	   and the back/forward arrows (their shortcuts stay), so the project and the worktree keep their names. */
	@container title-row (max-width: 900px) {
		.nav,
		.crumbs :global(.tab-sep),
		.seg.branch,
		.seg.last {
			display: none;
		}
		.seg.space {
			flex-shrink: 0;
		}
	}
	.space {
		font-weight: 650;
		color: var(--ca-text-primary);
	}
</style>
