<script lang="ts">
	/** A conversation or terminal of the project, whichever copy it runs in: one press goes to it. */
	import { Tooltip } from "@codeatlasdev/ui";
	import { Ellipsis, GitBranch, SquareTerminal } from "@lucide/svelte";
	import AgentGlyph from "#lib/components/AgentGlyph.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import RowMore from "#lib/components/RowMore.svelte";
	import { fromMenu } from "#lib/components/rowEvent.ts";
	import { dragItem } from "#lib/folders/drag.ts";
	import { chatItem } from "#lib/folders/folders.svelte.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { upperFirst } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { isShown, showTab, type OpenRow } from "#lib/stores/openAgents.ts";
	import { pr, rollup } from "#lib/stores/pr.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { prChip } from "./model.ts";
	import { shortBranch } from "./work.ts";
	import WorkMenu from "./WorkMenu.svelte";
	import "#lib/shell/side/side.css";

	let {
		a,
		twin = false,
		root,
	}: {
		a: OpenRow;
		/** Another row has this name: the branch is said in words. */
		twin?: boolean;
		/** The project whose folders this row can go into; without it, it goes into none. */
		root?: string | undefined;
	} = $props();

	const item = $derived(root && a.tab.conversation ? chatItem(a.tab.conversation) : null);

	const w = $derived(ws.worktree(a.at));
	const linked = $derived(!!w && !w.isMain);
	const on = $derived(isShown(a.tab));
	const view = $derived(pr.views[a.at]);
	const about = $derived.by(() => {
		const p = store.projects.find((x) => x.id === a.at);
		const computer =
			computers.elsewhere(p?.computer)?.name ??
			p?.host?.replace(/^ssh:/, "") ??
			upperFirst(m.common_os_your_computer());
		const request = w?.linkedPr ? prChip(w.linkedPr, view?.state) : "";
		return [a.name, a.branch, w?.path, computer, request].filter(Boolean).join("\n");
	});

	let menu: RowMore | undefined = $state();
</script>

<div
	class="work side-row"
	data-on={on || undefined}
	style:--side-accent={shell.accent(a.repoId)}
	role="presentation"
	draggable={item ? "true" : undefined}
	ondragstart={item ? dragItem(item) : undefined}
	oncontextmenu={(e) => {
		e.preventDefault();
		if (!fromMenu(e)) menu?.openAt(e);
	}}
>
	<Tooltip content={about} side="right" delay={400} class="work-tip">
		{#snippet triggerChild(props)}
			<button {...props} class="go" aria-current={on ? "true" : undefined} onclick={() => showTab(a.tab)}>
				{#if a.agent}<AgentLogo agent={a.agent} size={14} />{:else}<SquareTerminal size={14} />{/if}
				<span class="name">{a.name}</span>
				{#if twin && a.branch}
					<small class="at">{shortBranch(a.branch)}</small>
				{:else if linked}
					<span class="mark" role="img" aria-label={a.branch ?? w?.name}><GitBranch size={11} /></span>
				{/if}
				{#if w?.linkedPr}
					<span class="chip" class:bad={view && rollup(view) === "failed"}>
						{m.sidebar_worktree_row_pr({ number: w.linkedPr })}
					</span>
				{/if}
				{#if a.state && a.state !== "idle"}<AgentGlyph state={a.state} />{/if}
			</button>
		{/snippet}
	</Tooltip>
	<RowMore label={m.sidebar_work_menu({ name: a.name })} class="hover-btn" bind:this={menu}>
		{#snippet icon()}<Ellipsis size={14} />{/snippet}
		<WorkMenu {a} {root} {item} />
	</RowMore>
</div>

<style>
	.work {
		display: flex;
		flex: none;
		align-items: center;
		height: 28px;
		margin-left: 14px;
		padding-right: 4px;
	}
	.go {
		display: flex;
		flex: 1;
		align-items: center;
		gap: 7px;
		min-width: 0;
		height: 100%;
		padding: 0 4px 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		color: var(--ca-text-primary);
		text-align: left;
		outline: none;
	}
	/* A branch or a folder is one long word: it breaks inside the tip, a fact per line. */
	:global(.work-tip) {
		white-space: pre-line;
		overflow-wrap: anywhere;
	}
	.go > :global(svg) {
		flex: none;
	}
	.name {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 500;
	}
	.mark {
		display: inline-flex;
		flex: none;
		color: var(--ca-text-secondary);
	}
	/* The branch helps to tell two rows apart, but the name comes first. */
	.at {
		flex: 0 8 auto;
		min-width: 0;
		max-width: 42%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: 10.5px;
		color: var(--ca-text-secondary);
	}
	.chip {
		flex: none;
		padding: 0 5px;
		border-radius: 4px;
		font-size: 10px;
		white-space: nowrap;
		color: var(--ca-text-secondary);
		background: color-mix(in oklab, var(--ca-text-primary) 8%, transparent);
	}
	.chip.bad {
		background: color-mix(in oklab, var(--ca-semantic-error) 20%, transparent);
		color: var(--ca-semantic-error);
	}
	.work:hover :global(.hover-btn),
	.work:focus-within :global(.hover-btn),
	/* An open menu is anchored here: hidden, the menu is placed against nothing, partly outside the window (#1531). */
	.work :global(.hover-btn[aria-expanded="true"]) {
		display: inline-flex;
	}
</style>
