<script lang="ts">
	/** One hunk as a table: line numbers, comment gutter, highlighted code, review notes and the draft box. */
	import { MessageSquarePlus } from "@lucide/svelte";
	import DiffNotes from "./DiffNotes.svelte";
	import type { DiffHunk } from "#lib/api.ts";
	import type { DiffComment } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	export interface Draft {
		path: string;
		line: number;
		side: "old" | "new";
		text: string;
	}

	let {
		path,
		hunk,
		tokens,
		cols,
		comments,
		draft = $bindable(),
		onsave,
		onresolve,
	}: {
		path: string;
		hunk: DiffHunk;
		/** Highlighted HTML per line of this hunk, once the grammar resolved. */
		tokens: string[] | undefined;
		/** Columns of the hunk's longest line. */
		cols: number;
		comments: DiffComment[];
		draft: Draft | null;
		onsave: () => void;
		onresolve: (id: string, resolved: boolean) => void;
	} = $props();
</script>

<table style:--cols={cols}>
	<colgroup><col class="no" /><col class="no" /><col class="gut" /><col /></colgroup>
	<tbody>
		{#each hunk.lines as l, li (li)}
			{@const side = l.kind === "del" ? "old" : "new"}
			{@const no = side === "old" ? l.old_no : l.new_no}
			{@const html = tokens?.[li]}
			<tr class={l.kind}>
				<td class="no">{l.old_no ?? ""}</td>
				<td class="no">{l.new_no ?? ""}</td>
				<td class="gut">
					{#if no !== undefined}
						<button
							class="add-note"
							title={m.git_diff_table_comment_c()}
							onclick={() => (draft = { path, line: no, side, text: "" })}
						>
							<MessageSquarePlus size={11} />
						</button>
					{/if}
				</td>
				<td class="code">
					<span class="sign">
						{l.kind === "add" ? "+" : l.kind === "del" ? "-" : " "}
					</span>{#if html !== undefined}{@html html}{:else}{l.text}{/if}
				</td>
			</tr>
			<DiffNotes {path} {side} line={no} cols={4} {comments} bind:draft {onsave} {onresolve} />
		{/each}
	</tbody>
</table>

<style>
	table {
		/* Wide enough for the longest line, so its end scrolls into view; the fixed layout keeps big diffs fast. */
		width: max(100%, calc(var(--cols) * 1ch + 170px));
		font-family: var(--mono);
		border-collapse: collapse;
		table-layout: fixed;
	}
	:global(.wrap) table {
		width: 100%;
	}
	col.no {
		width: 44px;
	}
	col.gut {
		width: 18px;
	}
	/* Numbers and the note gutter stay while the code moves under them, opaque and in the row's tint. */
	td.no,
	td.gut {
		position: sticky;
		left: 0;
		z-index: 1;
		background: linear-gradient(var(--tint, transparent), var(--tint, transparent)), var(--ca-surface-base);
	}
	td.no + td.no {
		left: 44px;
	}
	td.gut {
		left: 88px;
	}
	:global(.wrap) td.no,
	:global(.wrap) td.gut {
		position: static;
		background: none;
	}
	td.no {
		font-family: var(--atlas-ui-font, -apple-system, BlinkMacSystemFont, "SF Pro Text", var(--ca-font-sans));
		text-align: right;
		padding: 0 6px;
		color: var(--ca-text-disabled);
		font-variant-numeric: tabular-nums;
		user-select: none;
	}
	.add-note {
		opacity: 0;
		border: 0;
		background: none;
		padding: 0;
		color: var(--ca-brand-main);
	}
	tr:hover .add-note {
		opacity: 1;
	}
	td.code {
		white-space: pre;
		padding-right: 10px;
	}
	/* `.wrap` is set by the parent view ("Wrap" checkbox). */
	:global(.wrap) td.code {
		white-space: pre-wrap;
		word-break: break-all;
	}
	.sign {
		user-select: none;
		padding-right: 4px;
	}
	tr.add {
		--tint: color-mix(in oklab, var(--atlas-vcs-added, var(--ca-semantic-success)) 14%, transparent);
		background: var(--tint);
	}
	tr.add .sign {
		color: var(--atlas-vcs-added, var(--ca-semantic-success));
	}
	tr.del {
		--tint: color-mix(in oklab, var(--atlas-vcs-deleted, var(--ca-semantic-error)) 14%, transparent);
		background: var(--tint);
	}
	tr.del .sign {
		color: var(--atlas-vcs-deleted, var(--ca-semantic-error));
	}
	tr.ctx .sign {
		color: var(--ca-text-disabled);
	}
</style>
