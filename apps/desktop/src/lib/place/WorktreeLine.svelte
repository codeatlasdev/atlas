<script lang="ts">
	/** One copy of the project: its branch, what is in it and when it was last used. A press shows its files. */
	import { Spinner } from "@codeatlasdev/ui";
	import { Ellipsis, Pin } from "@lucide/svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";
	import RowMenu from "#lib/components/sidebar/RowMenu.svelte";
	import { prChip } from "#lib/components/sidebar/model.ts";
	import { sidebar } from "#lib/components/sidebar/state.svelte.ts";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { primaryKey } from "#lib/keys.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { pr, rollup } from "#lib/stores/pr.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { ProjectView } from "#lib/api.ts";
	import type { Kept } from "./worktreeFacts.svelte.ts";

	let {
		p,
		open,
		kept,
		onhover,
	}: {
		p: ProjectView;
		/** Names of the conversations and terminals open in it. */
		open: string[];
		/** What git answered; undefined while it is asked. */
		kept: Kept | undefined;
		onhover: (id: string | null) => void;
	} = $props();

	const w = $derived(ws.worktree(p.id));
	const name = $derived(w?.name ?? p.root.split("/").pop() ?? p.id);
	const branch = $derived(p.branch || w?.branch || "");
	/** The name, when the branch does not already say it. */
	const also = $derived(branch && branch !== name && !branch.endsWith(`/${name}`) ? name : "");
	const view = $derived(pr.views[p.id]);
	const work = $derived.by(() => {
		if (p.missing) return p.missing === "unreadable" ? m.sidebar_unreadable() : m.sidebar_not_found();
		if (kept === "dirty") return m.settings_general_workspace_state_dirty();
		if (kept === "unpushed") return m.sidebar_delete_dialog_unpushed();
		if (kept === "secrets") return m.sidebar_delete_dialog_secrets();
		if (kept === "locked") return m.sidebar_delete_dialog_locked_someone();
		if (kept === "unknown") return m.sidebar_delete_dialog_unknown();
		return "";
	});

	let menuTrigger: HTMLButtonElement | undefined = $state();

	function press(e: MouseEvent) {
		if (primaryKey(e)) {
			sidebar.multi[p.id] = !sidebar.multi[p.id];
			return;
		}
		sidebar.multi = {};
		shell.select(p.id);
	}
</script>

<li
	class="line"
	class:multi={sidebar.multi[p.id]}
	oncontextmenu={(e) => {
		e.preventDefault();
		if (!fromMenu(e)) menuTrigger?.click();
	}}
	onmouseenter={() => onhover(p.id)}
	onmouseleave={() => onhover(null)}
>
	<button class="go" title={p.root} onclick={press} onfocus={() => onhover(p.id)}>
		<span class="what">
			<span class="branch">{branch || name}</span>
			{#if also}<small>{also}</small>{/if}
			{#if p.pinned}<Pin size={11} aria-hidden="true" />{/if}
		</span>
		<span class="in">
			{#if worktrees.removing[p.id]}
				<span role="status" aria-label={m.sidebar_worktree_row_deleting()}><Spinner size={11} /></span>
			{/if}
			{#if open.length}
				<span class="talk">{open[0]}</span>
				{#if open.length > 1}<span class="more">+{open.length - 1}</span>{/if}
			{/if}
			{#if work}<span class="tag warn">{work}</span>{/if}
			{#if w?.linkedPr}
				<span class="tag" class:bad={view && rollup(view) === "failed"}>
					{prChip(w.linkedPr, view?.state)}
				</span>
			{/if}
			{#if p.running}<span class="tag">{m.place_worktree_stack()}</span>{/if}
			{#if w?.archived}<span class="tag">{m.place_worktree_archived()}</span>{/if}
			{#if kept === undefined && !p.missing}<span class="asking"><Spinner size={10} /></span>{/if}
		</span>
		<span class="used">{w ? relativeTime(w.lastActivityAt) : ""}</span>
	</button>
	<RowMore label={m.sidebar_worktree_row_worktree_menu()} class="worktree-menu" bind:el={menuTrigger}>
		{#snippet icon()}<Ellipsis size={14} />{/snippet}
		<RowMenu {p} {w} />
	</RowMore>
</li>

<style>
	.line {
		display: flex;
		align-items: center;
		gap: 2px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.line.multi {
		box-shadow: inset 0 0 0 1px var(--ca-brand-main);
		border-radius: 8px;
	}
	.go {
		display: grid;
		flex: 1;
		grid-template-columns: minmax(0, 5fr) minmax(0, 6fr) 7em;
		align-items: center;
		gap: 12px;
		min-width: 0;
		height: 34px;
		padding: 0 10px;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.go:hover {
		background: var(--ca-action-hover);
	}
	.go:focus-visible {
		outline: 2px solid var(--atlas-focus-ring, var(--ca-action-focus));
		outline-offset: -2px;
	}
	.what,
	.in {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		white-space: nowrap;
	}
	.branch,
	small,
	.talk,
	.tag {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.branch {
		flex: 0 1 auto;
		font-size: 13px;
		font-weight: 500;
	}
	small {
		flex: 0 4 auto;
		min-width: 8ch;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.talk {
		flex: 0 1 auto;
		font-size: 12.5px;
	}
	.more,
	.used {
		font-size: 12px;
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.used {
		text-align: end;
	}
	.tag {
		flex: 0 2 auto;
		padding: 1px 6px;
		border-radius: 4px;
		font-size: 11px;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
	}
	.tag.warn {
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 14%, transparent);
	}
	.tag.bad {
		color: var(--ca-semantic-error);
		background: color-mix(in oklab, var(--ca-semantic-error) 18%, transparent);
	}
	.asking {
		display: inline-flex;
		flex: none;
	}
	.line :global(.worktree-menu) {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.line :global(.worktree-menu:hover) {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
</style>
