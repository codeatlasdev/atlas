<!--
	On an empty chat: where it will work. This folder, or a worktree of its own with a branch named after the first
	message, which the person can change. While the worktree is created, what was sent waits here, in view.
-->
<script lang="ts">
	import { SegmentedControl, Spinner } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import type { Where } from "./where.ts";

	let {
		where,
		name,
		folder,
		creating,
		onwhere,
		onname,
	}: {
		where: Where;
		/** The branch name as it will be asked for. */
		name: string;
		/** The folder "this folder" stands for: its branch. */
		folder?: string | undefined;
		/** The messages waiting for the worktree being created. */
		creating?: string[] | undefined;
		onwhere: (where: Where) => void;
		onname: (name: string) => void;
	} = $props();
</script>

<div class="where">
	{#if creating}
		<p role="status"><Spinner size={12} /> {m.project_chat_where_creating({ name })}</p>
		{#each creating as words, i (i)}<p class="held">{words}</p>{/each}
	{:else}
		<SegmentedControl
			size="sm"
			aria-label={m.project_chat_where()}
			value={where}
			items={[
				{ value: "here", label: m.project_chat_where_here() },
				{ value: "new", label: m.project_chat_where_new() },
			]}
			onchange={(v) => onwhere(v as Where)}
		/>
		{#if where === "new"}
			<label>
				<span>{m.project_chat_where_branch()}</span>
				<input
					class="atlas-field"
					spellcheck="false"
					autocapitalize="off"
					placeholder={m.project_chat_where_branch_hint()}
					value={name}
					oninput={(e) => onname(e.currentTarget.value)}
				/>
			</label>
		{:else if folder}
			<span class="folder">{m.project_chat_where_on({ branch: folder })}</span>
		{/if}
	{/if}
</div>

<style>
	.where {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px 10px;
		min-width: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	label {
		display: flex;
		flex: 1 1 220px;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}
	label span {
		flex: none;
	}
	input {
		flex: 1;
		min-width: 0;
		font-size: 12px;
	}
	.folder {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	p {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		margin: 0;
		overflow-wrap: anywhere;
	}
	.held {
		display: block;
		padding: 4px 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: var(--ca-radius-md, 8px);
		color: var(--ca-text-primary);
	}
</style>
