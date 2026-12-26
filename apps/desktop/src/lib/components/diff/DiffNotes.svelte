<script lang="ts">
	/** Review notes under one diff line plus the draft box, as table rows spanning `cols` columns (shared by the unified and split tables). */
	import { Check } from "@lucide/svelte";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import type { DiffComment } from "#lib/stores/workspace.svelte.ts";
	import type { Draft } from "./DiffTable.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		path,
		side,
		line,
		cols,
		comments,
		draft = $bindable(),
		onsave,
		onresolve,
	}: {
		path: string;
		side: "old" | "new";
		line: number | undefined;
		cols: number;
		comments: DiffComment[];
		draft: Draft | null;
		onsave: () => void;
		onresolve: (id: string, resolved: boolean) => void;
	} = $props();

	let notes = $derived(
		line === undefined ? [] : comments.filter((c) => c.path === path && c.side === side && c.line === line),
	);
</script>

{#each notes as c (c.id)}
	<tr class="note-row">
		<td colspan={cols}>
			<div class="seen">
				<div class="note" class:resolved={c.resolved}>
					<span>{c.text}</span>
					{#if c.sent}<span class="dim">{m.git_diff_notes_sent()}</span>{/if}
					<button onclick={() => onresolve(c.id, !c.resolved)}>
						<Check size={11} />
						{c.resolved ? m.git_diff_notes_reopen() : m.git_diff_notes_resolve()}
					</button>
				</div>
			</div>
		</td>
	</tr>
{/each}
{#if draft && draft.path === path && draft.line === line && draft.side === side}
	<tr class="note-row">
		<td colspan={cols}>
			<div class="seen">
				<!-- svelte-ignore a11y_autofocus -->
				<textarea
					autofocus
					placeholder={m.git_diff_notes_placeholder({
						key: kbd("cmd-enter"),
						escape: m.common_keys_escape(),
					})}
					bind:value={draft.text}
					onkeydown={(e) => {
						if (e.key === "Enter" && primaryKey(e)) onsave();
						if (e.key === "Escape") draft = null;
					}}></textarea>
			</div>
		</td>
	</tr>
{/if}

<style>
	.note-row td {
		padding: 0;
	}
	/* The table is as wide as the longest line; a note keeps the width on screen (`100cqi` = the hunk's scroller). */
	.seen {
		position: sticky;
		left: 0;
		z-index: 2;
		box-sizing: border-box;
		width: 100cqi;
		padding: 4px 10px 4px 110px;
	}
	.note {
		display: flex;
		gap: 10px;
		align-items: center;
		padding: 6px 10px;
		border-radius: 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised, var(--ca-surface-base));
		font-family: system-ui;
	}
	.note.resolved {
		color: var(--ca-text-secondary);
	}
	.note button {
		margin-left: auto;
		display: inline-flex;
		gap: 3px;
		align-items: center;
		border: 0;
		background: none;
		font: inherit;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	textarea {
		width: 100%;
		min-height: 56px;
		font: inherit;
		font-family: system-ui;
		padding: 6px 8px;
		border-radius: 6px;
		border: 1px solid var(--ca-brand-main);
		background: var(--ca-surface-base);
		color: inherit;
	}
	.dim {
		color: var(--ca-text-secondary);
		font-weight: 400;
	}
</style>
