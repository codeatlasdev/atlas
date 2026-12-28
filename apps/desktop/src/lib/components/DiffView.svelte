<script lang="ts">
	import { untrack } from "svelte";
	import { Checkbox, DropdownMenu, DropdownMenuItem, Select } from "@codeatlasdev/ui";
	import { Plus, Minus, Send, RefreshCw } from "@lucide/svelte";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { git, errText, type FileDiff, type DiffHunk } from "#lib/api.ts";
	import { hunkPatch, reviewPrompt } from "#lib/review.ts";
	import { uid, ws, type DiffComment } from "#lib/stores/workspace.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import DiffTable, { type Draft } from "./diff/DiffTable.svelte";
	import SplitTable from "./diff/SplitTable.svelte";
	import { prefs } from "#lib/stores/prefs.svelte.ts";
	import { savePref } from "#lib/settings/savePref.ts";
	import { pending } from "#lib/stores/pending.svelte.ts";
	import PathText from "./PathText.svelte";
	import NotRepoState from "./NotRepoState.svelte";
	import { classifyGitError } from "#lib/gitErrors.ts";
	import { gitToast } from "#lib/gitToast.ts";
	import { highlightFiles } from "./diff/highlight.ts";
	import { diffRows, fileRowIndex, type DiffRow } from "./diff/diffRows.ts";
	import VirtualList from "./VirtualList.svelte";
	import { createHunkScroll } from "./diff/hunkScroll.ts";
	import { m } from "#lib/i18n/m.ts";
	import { statusText } from "#lib/gitText.ts";

	let {
		worktreeId,
		mode = "base",
		only,
		focused = false,
	}: {
		worktreeId: string;
		mode?: "working" | "staged" | "base";
		only?: string;
		focused?: boolean;
	} = $props();

	const IMAGE = /\.(png|jpe?g|gif|webp|svg)$/i;

	// Raw: replaced whole, never edited. Deep state copied every line of a large diff into a proxy (0.7 s for 400,000).
	let files = $state.raw<FileDiff[]>([]);
	let base = $state<string | null>(null);
	let baseRef = $state("");
	let curMode = $state<"working" | "staged" | "base">("base");
	let loading = $state(true);
	/** Why the last load failed. */
	let error = $state("");
	/** The `source` the shown files were loaded for. */
	let shownSource = $state("");
	/** The folder is not a git repository: there is no diff, only `git init` (#505). */
	let notRepo = $state(false);
	let selected = $state<string | null>(null);
	let wrap = $state(false);
	let tokens = $state.raw<Record<string, string[]>>({});
	let draft = $state<Draft | null>(null);
	let commits = $state<string[]>([]);
	let list: ReturnType<typeof VirtualList<DiffRow>> | undefined = $state();
	let firstVisible = $state(0);
	const hunkScroll = createHunkScroll(m.git_diff_table_scroll_sideways());

	$effect(() => {
		curMode = mode;
	});

	let view = $derived(prefs.value.diff.view);
	let comments = $derived(ws.doc.diffComments[worktreeId] ?? []);
	let shown = $derived(only ? files.filter((f) => f.path === only) : files);
	let open = $derived(comments.filter((c) => !c.resolved));
	/** The files flattened into windowed rows: the DOM holds the screen, not the diff. */
	let rows = $derived(diffRows(shown, tokens));

	/** The file whose rows are at the top edge: its header stays pinned (a row inside a window cannot be `sticky`). */
	let current = $derived(rows[firstVisible]?.f);

	function reveal(path: string) {
		selected = path;
		void list?.scrollToIndex(fileRowIndex(rows, path), "start");
	}

	// What a load depends on, as ONE string: `$derived` compares by value, so a parent that re-spreads its props (a
	// space switch flips `focused` and rebuilds the `<Lazy props>` object) cannot re-run the load. Each reload is a
	// `git diff`, a reset of every highlighted row and a rewrite of the whole table.
	let source = $derived(JSON.stringify([worktreeId, curMode, baseRef]));

	/** A newer load wins over a slower older one. */
	let asked = 0;

	async function load() {
		const mine = ++asked;
		const from = source;
		loading = true;
		try {
			const r = await git.diff(worktreeId, curMode, baseRef || undefined);
			if (mine !== asked) return;
			notRepo = false;
			error = "";
			shownSource = from;
			files = r.files;
			base = r.base;
			tokens = {};
			void highlightFiles(
				r.files,
				(batch) => (tokens = { ...tokens, ...batch }),
				() => mine === asked,
			);
		} catch (e) {
			if (mine !== asked) return;
			const problem = classifyGitError(errText(e));
			notRepo = problem.kind === "not-repo";
			error = notRepo ? "" : problem.message;
			// The same comparison keeps what it showed; another one's files must not sit under this one's name.
			if (notRepo || shownSource !== from) files = [];
		} finally {
			if (mine === asked) loading = false;
		}
	}

	$effect(() => {
		void source;
		void untrack(load);
	});

	// Same rule as the load above: the commit list for the base picker depends on these values, not on a re-spread.
	let commitsFor = $derived(curMode === "base" && !only ? worktreeId : null);
	$effect(() => {
		const id = commitsFor;
		if (id)
			git.run(id, ["log", "--oneline", "-50"]).then((r) => (commits = r.stdout.split("\n").filter(Boolean)));
	});

	let gitKey = $derived(`git:${worktreeId}`);
	/** A patch is for the files on screen: not while git is busy, and not while they belong to another comparison. */
	let staging = $derived(!!pending.label(gitKey) || shownSource !== source);

	/** No patch of one hunk applies to these: an untracked file, a change of kind, a combined (conflict) diff. */
	const wholeFile = (f: FileDiff) => ["untracked", "typechange", "conflict"].includes(f.status);

	function stage(f: FileDiff, h?: DiffHunk) {
		const unstage = curMode === "staged";
		return pending.run(gitKey, "stage", async () => {
			try {
				const r =
					!h || wholeFile(f)
						? await git.run(
								worktreeId,
								unstage ? ["restore", "--staged", "--", f.path] : ["add", "--", f.path],
							)
						: await git.run(
								worktreeId,
								["apply", "--cached", ...(unstage ? ["-R"] : []), "-"],
								hunkPatch(f, h),
							);
				if (r.code !== 0) gitToast(r.stderr || r.stdout);
			} catch (e) {
				gitToast(errText(e));
			}
			// Before the lock opens: the next patch must be cut from the new diff.
			await load();
		});
	}

	function addComment() {
		if (!draft?.text.trim()) return;
		const c: DiffComment = {
			id: uid(),
			path: draft.path,
			line: draft.line,
			side: draft.side,
			text: draft.text.trim(),
			resolved: false,
			createdAt: Date.now(),
		};
		ws.doc.diffComments[worktreeId] = [...comments, c];
		draft = null;
	}

	function setResolved(id: string, v: boolean) {
		ws.doc.diffComments[worktreeId] = comments.map((c) => (c.id === id ? { ...c, resolved: v } : c));
	}

	async function sendTo(tabId: string | null) {
		const notes = open;
		if (!notes.length) return;
		const text = reviewPrompt(notes);
		if (tabId) await agents.send(tabId, text);
		else await agents.launch(worktreeId, agents.defaultAgent, { prompt: text });
		ws.doc.diffComments[worktreeId] = comments.map((c) =>
			notes.some((n) => n.id === c.id) ? { ...c, sent: true } : c,
		);
		marked("sent").success(m.git_diff_view_sent_notes({ count: notes.length }));
	}

	function jump(delta: 1 | -1) {
		if (!shown.length) return;
		const i = Math.max(
			0,
			shown.findIndex((f) => f.path === selected),
		);
		const next = shown[(i + delta + shown.length) % shown.length];
		reveal(next.path);
	}

	function onkeydown(e: KeyboardEvent) {
		if (!focused || only) return;
		if (e.key === "F7") {
			jump(e.shiftKey ? -1 : 1);
			e.preventDefault();
		}
	}
</script>

<svelte:window {onkeydown} />

<div class="diff" class:wrap>
	{#if notRepo}
		<NotRepoState {worktreeId} onInit={load} />
	{:else}
		{#if !only}
			<div class="toolbar">
				<Select
					size="sm"
					width="auto"
					hideLabel
					label={m.git_diff_view_compare()}
					bind:value={curMode}
					options={[
						{
							value: "base",
							label: base ? m.git_diff_view_vs_base_ref({ base }) : m.git_diff_view_vs_base(),
						},
						{ value: "working", label: m.git_diff_view_unstaged() },
						{ value: "staged", label: m.git_diff_view_staged() },
					]}
				/>
				{#if curMode === "base"}
					<Select
						size="sm"
						width="auto"
						hideLabel
						label={m.git_diff_view_compare_base()}
						bind:value={baseRef}
						options={[
							{ value: "", label: m.git_diff_view_branch_base() },
							{ value: "HEAD", label: m.git_diff_view_head() },
							...commits.map((c) => ({ value: c.split(" ")[0], label: c })),
						]}
					/>
				{/if}
				<Select
					size="sm"
					width="auto"
					hideLabel
					label={m.git_diff_view_diff_layout()}
					value={view}
					options={[
						{ value: "unified", label: m.git_diff_view_unified() },
						{ value: "split", label: m.git_diff_view_split() },
					]}
					onchange={(v) => savePref("diff", { view: v === "split" ? "split" : "unified" })}
				/>
				<Checkbox bind:checked={wrap} label={m.git_diff_view_wrap()} />
				<button title={m.git_diff_view_refresh()} onclick={load}><RefreshCw size={12} /></button>
				<span class="spacer"></span>
				{#if open.length}
					<DropdownMenu align="end">
						{#snippet trigger()}
							<span class="send">
								<Send size={12} />
								{m.git_diff_view_send_notes({ count: open.length })}
							</span>
						{/snippet}
						{#each agents.tabsIn(worktreeId) as t (t.id)}
							<DropdownMenuItem onclick={() => sendTo(t.id)}>
								{(t.pty && ws.titles[t.pty]) || t.label}
							</DropdownMenuItem>
						{/each}
						<DropdownMenuItem onclick={() => sendTo(null)}>
							{m.git_diff_view_new_defaultagent_session({
								defaultAgent: agents.defaultAgent,
							})}
						</DropdownMenuItem>
					</DropdownMenu>
				{/if}
			</div>
		{/if}
		{#if error}
			<p class="failed" role="alert">{m.git_diff_view_could_not_load({ error })}</p>
		{/if}
		<div class="split">
			{#if !only}
				<nav class="tree">
					{#each files as f (f.path)}
						<button class="file {f.status}" class:on={selected === f.path} onclick={() => reveal(f.path)}>
							<span class="st">{f.status[0].toUpperCase()}</span>
							<PathText path={f.path} />
							{#if comments.some((c) => c.path === f.path && !c.resolved)}<span class="dot"></span>{/if}
						</button>
					{:else}
						{#if loading}
							<p class="empty">{m.common_state_loading()}</p>
						{:else if !error}
							<p class="empty">{m.git_diff_view_no_changes()}</p>
						{/if}
					{/each}
				</nav>
			{/if}
			{#if rows.length}
				<VirtualList
					bind:this={list}
					bind:firstVisible
					class="files holds-scroll-x"
					items={rows}
					key={(r) => r.key}
					estimate={20}
					overscan={4}
				>
					{#snippet header()}
						{#if current && rows[firstVisible]?.kind !== "file"}
							<div class="pin">
								<span class="mono">{current.path}</span>
							</div>
						{/if}
					{/snippet}
					{#snippet item(r)}
						{#if r.kind === "file"}
							<header>
								<span class="mono">{r.f.old_path ? `${r.f.old_path} → ` : ""}{r.f.path}</span>
								<span class="dim">{statusText(r.f.status)}</span>
								<button class="act" disabled={staging} onclick={() => stage(r.f)}>
									{curMode === "staged" ? m.git_diff_view_unstage_file() : m.git_diff_view_stage_file()}
								</button>
							</header>
						{:else if r.kind === "binary"}
							{#if IMAGE.test(r.f.path)}
								<p class="dim pad">{m.git_diff_view_image_changed_open_the_file()}</p>
							{:else}
								<p class="dim pad">{m.git_diff_view_binary_file()}</p>
							{/if}
						{:else if r.kind === "hunk"}
							<div class="hunk-head">
								<span class="mono">{r.hunk.header}</span>
								{#if !wholeFile(r.f)}
									<button
										class="act"
										disabled={staging}
										onclick={() => stage(r.f, r.hunk)}
										title={curMode === "staged"
											? m.git_diff_view_unstage_hunk()
											: m.git_diff_view_stage_hunk()}
									>
										{#if curMode === "staged"}<Minus size={11} />{:else}<Plus size={11} />{/if}
									</button>
								{/if}
							</div>
						{:else}
							<!-- `scroll-x`: the native swipe engine leaves a sideways gesture over it to the diff. -->
							<div
								class="hunk-scroll scroll-x"
								class:side-by-side={view === "split"}
								use:hunkScroll={`${r.f.path}#${r.hi}`}
							>
								{#if view === "split"}
									<SplitTable
										path={r.f.path}
										hunk={r.hunk}
										tokens={r.tokens}
										cols={r.cols}
										{comments}
										bind:draft
										onsave={addComment}
										onresolve={setResolved}
									/>
								{:else}
									<DiffTable
										path={r.f.path}
										hunk={r.hunk}
										tokens={r.tokens}
										cols={r.cols}
										{comments}
										bind:draft
										onsave={addComment}
										onresolve={setResolved}
									/>
								{/if}
							</div>
						{/if}
					{/snippet}
				</VirtualList>
			{:else if only && (loading || !error)}
				<p class="empty">{loading ? m.common_state_loading() : m.git_diff_view_no_changes_in_file()}</p>
			{/if}
		</div>
	{/if}
</div>

<style>
	.diff {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-height: 0;
		min-width: 0;
		font-size: 12px;
		container-type: inline-size;
	}
	.toolbar {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px;
		padding: 6px 10px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.toolbar button {
		display: inline-flex;
		align-items: center;
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
	}
	.spacer {
		flex: 1;
	}
	.hunk-scroll {
		overflow-x: auto;
		overflow-y: hidden;
		overscroll-behavior-x: contain;
		container-type: inline-size;
	}
	.wrap .hunk-scroll {
		overflow: visible;
	}
	.send {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		padding: 3px 10px;
		border-radius: 6px;
		background: var(--ca-brand-fill);
		color: var(--ca-brand-contrast);
		font-weight: 600;
	}
	.split {
		flex: 1;
		display: flex;
		min-height: 0;
	}
	.tree {
		width: 240px;
		flex-shrink: 0;
		overflow-y: auto;
		border-right: 0.5px solid var(--ca-outline-subtle);
		padding: 4px;
		resize: horizontal;
	}
	.file {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 4px 6px;
		border: 0;
		border-radius: 5px;
		background: none;
		font: inherit;
		color: inherit;
		text-align: left;
	}
	.file.on,
	.file:hover {
		background: var(--ca-action-hover);
	}
	.st {
		width: 12px;
		font-weight: 700;
		font-size: 10.5px;
	}
	.added .st,
	.untracked .st {
		color: var(--atlas-vcs-added, var(--ca-semantic-success));
	}
	.typechange .st,
	.modified .st {
		color: var(--atlas-vcs-modified, var(--ca-semantic-warning));
	}
	.renamed .st {
		color: var(--atlas-vcs-renamed, var(--ca-semantic-info));
	}
	.conflict .st,
	.deleted .st {
		color: var(--atlas-vcs-deleted, var(--ca-semantic-error));
	}
	.dot {
		width: 6px;
		height: 6px;
		border-radius: 3px;
		background: var(--ca-brand-main);
	}
	:global(.vl.files) {
		flex: 1;
	}
	.pin {
		position: sticky;
		top: 0;
		z-index: 2;
		height: 0;
		overflow: visible;
	}
	.pin > span {
		display: block;
		padding: 6px 10px;
		background: var(--ca-surface-base);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		font-weight: 600;
	}
	header {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 6px 10px;
		background: var(--ca-surface-base);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		font-weight: 600;
	}
	.act {
		margin-left: auto;
		display: inline-flex;
		align-items: center;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 5px;
		background: none;
		font: inherit;
		font-size: 11px;
		padding: 1px 6px;
		white-space: nowrap;
		flex-shrink: 0;
		color: var(--ca-text-secondary);
	}
	.hunk-head {
		display: flex;
		align-items: center;
		padding: 3px 10px;
		background: color-mix(in oklab, var(--ca-semantic-info) 8%, transparent);
		color: var(--ca-text-secondary);
	}
	.mono {
		font-family: var(--mono);
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.dim {
		color: var(--ca-text-secondary);
		font-weight: 400;
	}
	.pad {
		padding: 10px;
	}
	.act:disabled {
		opacity: 0.4;
	}
	.failed {
		margin: 0;
		padding: 6px 10px;
		color: var(--ca-semantic-error);
		overflow-wrap: anywhere;
	}
	/* A narrow split: the diff takes the whole width, F7 still steps through the files. */
	@container (max-width: 600px) {
		.tree {
			display: none;
		}
	}
	.empty {
		padding: 16px;
		color: var(--ca-text-secondary);
	}
</style>
