<!--
	Inside the message box of a chat nothing was said in: where it will work. The project, this folder or a worktree of its
	own, and the branch, which is named after the message until the person writes another.
-->
<script lang="ts">
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { Check, ChevronDown, Folder, GitBranch } from "@lucide/svelte";
	import type { Snippet } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import ProjectIcon from "#lib/shell/ProjectIcon.svelte";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import type { Where } from "./where.ts";

	let {
		worktreeId,
		where,
		name,
		onwhere,
		onname,
		onproject,
		more,
	}: {
		worktreeId: string;
		/** Absent where there is nothing to choose: a plain folder has no worktrees. */
		where?: Where | undefined;
		/** The branch name as it will be asked for. */
		name: string;
		onwhere: (where: Where) => void;
		onname: (name: string) => void;
		onproject: (id: string) => void;
		/** What else the place has to say on this line. */
		more?: Snippet | undefined;
	} = $props();

	const here = $derived(ws.worktree(worktreeId));
	const repo = $derived(here?.repoId ?? worktreeId);
	const project = $derived(store.projects.find((p) => p.id === repo));
	const projects = $derived(store.sorted.filter((p) => !p.parent && !p.missing));
	const WAYS = [
		{ value: "here", label: () => m.project_chat_where_here() },
		{ value: "new", label: () => m.project_chat_where_new() },
	] as const;
	const way = $derived(WAYS.find((w) => w.value === where));
</script>

<div class="place">
	<DropdownMenu align="start">
		{#snippet triggerChild(props)}
			<button type="button" {...props} class="chip" title={m.project_chat_place_project()}>
				<ProjectIcon id={repo} size={15} />
				<span class="words">{project?.name ?? here?.name}</span>
				{#if projects.length > 1}<ChevronDown size={11} aria-hidden="true" />{/if}
			</button>
		{/snippet}
		{#each projects as p (p.id)}
			<DropdownMenuItem onclick={() => p.id !== repo && onproject(p.id)}>
				{#snippet icon()}{#if p.id === repo}<Check />{:else}<ProjectIcon id={p.id} size={15} />{/if}{/snippet}
				{p.name}
			</DropdownMenuItem>
		{/each}
	</DropdownMenu>
	{#if way}
		<DropdownMenu align="start">
			{#snippet triggerChild(props)}
				<button type="button" {...props} class="chip" title={m.project_chat_where()}>
					<Folder size={13} aria-hidden="true" />
					<span class="words">{way.label()}</span>
					<ChevronDown size={11} aria-hidden="true" />
				</button>
			{/snippet}
			{#each WAYS as w (w.value)}
				<DropdownMenuItem onclick={() => onwhere(w.value)}>
					{#snippet icon()}{#if w.value === where}<Check />{/if}{/snippet}
					{w.label()}
				</DropdownMenuItem>
			{/each}
		</DropdownMenu>
	{/if}
	{#if where === "new"}
		<label class="atlas-field branch">
			<GitBranch size={13} aria-hidden="true" />
			<input
				aria-label={m.project_chat_where_branch()}
				spellcheck="false"
				autocapitalize="off"
				placeholder={m.project_chat_where_branch_hint()}
				value={name}
				oninput={(e) => onname(e.currentTarget.value)}
			/>
		</label>
	{:else if here?.branch}
		<span class="chip said"
			><GitBranch size={13} aria-hidden="true" /><span class="words">{here.branch}</span></span
		>
	{/if}
	{@render more?.()}
</div>

<style>
	.place {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px;
		min-width: 0;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		max-width: 100%;
		height: 26px;
		box-sizing: border-box;
		padding: 0 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.chip :global(svg) {
		flex: none;
		/* Level with the middle of the capitals beside it. */
		margin-top: 1px;
	}
	button.chip:hover,
	button.chip[aria-expanded="true"] {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	/* The computer, when there is more than one, is one more of these. */
	.place :global(.run .pick) {
		border: 0;
		border-radius: 8px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.place :global(.run .pick b) {
		font-weight: inherit;
	}
	.words {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.branch {
		display: inline-flex;
		flex: 1 1 180px;
		align-items: center;
		gap: 6px;
		max-width: 320px;
		height: 26px;
		box-sizing: border-box;
		padding: 0 8px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.branch :global(svg) {
		flex: none;
	}
	.branch input {
		flex: 1;
		min-width: 0;
		padding: 0;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
		text-overflow: ellipsis;
	}
	input::placeholder {
		color: var(--ca-text-secondary);
	}
</style>
