<script lang="ts">
	import { usePoll } from "#lib/clock.svelte.ts";
	import { onMount, tick, untrack } from "svelte";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import {
		Button,
		DropdownMenu,
		DropdownMenuItem,
		RadioGroup,
		Spinner,
		TextArea,
		toast,
	} from "@codeatlasdev/ui";
	import { Plus, Minus, Undo2, Sparkles, Ellipsis, GitPullRequest, Square, RefreshCw } from "@lucide/svelte";
	import { git, errText, type GitEntry, type GitStatus } from "#lib/api.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { commitMessages } from "#lib/stores/commitMessage.svelte.ts";
	import ShipCard from "#lib/components/ShipCard.svelte";
	import { pending } from "#lib/stores/pending.svelte.ts";
	import { providerHint } from "#lib/commitMessage.ts";
	import { openFile, openDiff } from "#lib/stores/files.svelte.ts";
	import {
		identityMissing,
		identityProblem,
		isIdentityError,
		readIdentity,
		saveIdentity,
		type IdentityScope,
	} from "#lib/gitIdentity.ts";
	import VirtualList from "#lib/components/VirtualList.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { pr } from "#lib/stores/pr.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { statusGroups } from "#lib/stores/tree.ts";
	import { gitStatus } from "#lib/stores/gitStatus.ts";
	import { classifyGitError } from "#lib/gitErrors.ts";
	import { commitErrorText, commitNotice } from "#lib/commitMessage.ts";
	import PathText from "./PathText.svelte";
	import PointerMenu, { type PointerMenuItem } from "#lib/components/PointerMenu.svelte";
	import NotRepoState from "./NotRepoState.svelte";
	import { m } from "#lib/i18n/m.ts";
	import ArtNote from "#lib/art/ArtNote.svelte";
	import { operationText } from "#lib/gitText.ts";

	/** Porcelain status letter → `.code` class (anything else reads as modified). */
	const CODE_KIND: Record<string, string> = {
		A: "added",
		U: "added",
		D: "deleted",
		R: "renamed",
		C: "renamed",
		"!": "clash",
	};

	let { worktreeId }: { worktreeId: string } = $props();

	let st = $state<GitStatus | null>(null);
	/** The folder is not a git repository: nothing to stage or commit, only `git init` (#505). */
	let notRepo = $state(false);
	/** The worktree's terminal host is not answering: said where the branch goes. */
	let silent = $state.raw<() => string>();
	/** Why the last status refresh failed; the list below it is the one from before. */
	let statusError = $state<string | null>(null);
	let message = $derived(commitMessages.draft(worktreeId).message);
	let instruction = $derived(commitMessages.draft(worktreeId).instruction);
	/** The git action running in this worktree, from this panel, an earlier one or the diff view. */
	let gitKey = $derived(`git:${worktreeId}`);
	let busy = $derived(pending.label(gitKey));
	let failure = $state<string | null>(null);
	/** The action `failure` belongs to: a commit's error is about that message and that staged set, nothing else's. */
	let failureOf = $state<string | null>(null);
	/** Commit identity form: shown instead of git's "Author identity unknown"; `amend` is what Save & commit retries. */
	let who = $state<{
		name: string;
		email: string;
		scope: IdentityScope;
		amend: boolean;
		saving: boolean;
		error: string;
	} | null>(null);
	let showInstruction = $state(false);
	let gen = $derived(commitMessages.run(worktreeId));
	let hint = $derived(providerHint(commitMessages.provider));
	/** A failed command in words, with git's own output next to it (the raw text is what "Fix with AI" sends). */
	let problem = $derived(failure ? classifyGitError(failure) : null);

	let groups = $derived(statusGroups(st?.entries ?? []));
	let staged = $derived(groups.staged);
	let changes = $derived(groups.changes);
	let untracked = $derived(groups.untracked);
	let conflicts = $derived(groups.conflicts);

	type Group = "staged" | "changes" | "untracked" | "conflicts";
	/** The panel's one windowed list: each non-empty group's header, then its entries. */
	type Row =
		| { key: string; kind: "group"; title: string; list: GitEntry[]; group: Group }
		| { key: string; kind: "entry"; e: GitEntry; group: Group };
	let rows = $derived.by((): Row[] => {
		const out: Row[] = [];
		const shown: [string, GitEntry[], Group][] = [
			[m.git_commit_group_conflicts(), conflicts, "conflicts"],
			[m.git_commit_group_staged(), staged, "staged"],
			[m.git_commit_group_changes(), changes, "changes"],
			[m.git_commit_group_untracked(), untracked, "untracked"],
		];
		for (const [title, list, group] of shown) {
			if (!list.length) continue;
			out.push({ key: `g:${group}`, kind: "group", title, list, group });
			for (const e of list) out.push({ key: group + e.path, kind: "entry", e, group });
		}
		return out;
	});
	let vl: ReturnType<typeof VirtualList<Row>> | undefined = $state();
	let scroller: HTMLDivElement | undefined = $state();

	/** Arrow keys, Home and End between entries: rows are windowed, so Tab alone would never reach the far ones. */
	async function stepEntry(key: string, to: "next" | "prev" | "first" | "last") {
		const forward = to === "next" || to === "first";
		let i =
			to === "first"
				? 0
				: to === "last"
					? rows.length - 1
					: rows.findIndex((r) => r.key === key) + (forward ? 1 : -1);
		while (rows[i] && rows[i].kind !== "entry") i += forward ? 1 : -1;
		if (!rows[i]) return;
		vl?.reveal(i);
		await tick();
		scroller?.querySelector<HTMLElement>(`[data-key="${CSS.escape(rows[i].key)}"]`)?.focus();
	}

	const STEP: Record<string, "next" | "prev" | "first" | "last"> = {
		ArrowDown: "next",
		ArrowUp: "prev",
		Home: "first",
		End: "last",
	};
	let ahead = $derived(st?.ab ? Number(st.ab.split(" ")[0].slice(1)) : 0);
	let behind = $derived(st?.ab ? Number(st.ab.split(" ")[1].slice(1)) : 0);

	const refresh = () => gitStatus.refresh(worktreeId);

	usePoll(5000, () => true, refresh);

	onMount(() => {
		void commitMessages.loadProvider();
		const hostKey = ws.worktree(worktreeId)?.hostId ?? "local";
		// On demand: only a host that does not answer needs more than the listener.
		const silentHosts = import("#lib/stores/hostSilent.ts");
		let gone = false;
		let unwatch: (() => void) | undefined;
		void silentHosts.then(({ watchHostSilent }) => {
			if (gone) return;
			unwatch = watchHostSilent(hostKey, (now) => {
				if (silent && !now) void refresh();
				silent = now;
			});
		});
		// Fed on mount and on every fs event inside this worktree, debounced and shared with the Explorer (#307).
		const off = gitStatus.watch(worktreeId, ws.worktree(worktreeId)?.path ?? "", {
			status: (s) => {
				st = s;
				notRepo = false;
				statusError = null;
			},
			error: async (e) => {
				const problem = classifyGitError(errText(e));
				notRepo = problem.kind === "not-repo";
				if (notRepo) return void (st = null);
				// A silent host is said in the header: git's error would only be its deadline.
				const { isHostSilent } = await silentHosts;
				if (!(await isHostSilent(hostKey))) statusError = problem.message;
			},
		});
		return () => {
			gone = true;
			off();
			unwatch?.();
		};
	});

	const gitHere = (args: string[]) => git.run(worktreeId, args);

	/** Only under the lock of `gitKey`. */
	async function exec(label: string, args: string[], stdin?: string): Promise<boolean> {
		failure = null;
		failureOf = null;
		try {
			const r = await git.run(worktreeId, args, stdin);
			if (r.code !== 0) {
				failure = (r.stderr || r.stdout).trim();
				failureOf = label;
				return false;
			}
			return true;
		} catch (e) {
			failure = errText(e);
			failureOf = label;
			return false;
		} finally {
			await refresh();
		}
	}

	const run = (label: string, args: string[]) => pending.run(gitKey, label, () => exec(label, args));

	// A commit error describes one message and one staged set. Once either changes (an edit, a commit or an unstage
	// from the terminal or an agent) it is history, and leaving it next to a different state reads as a live failure.
	let stagedKey = $derived(staged.map((e) => `${e.x}${e.path}`).join("\0"));
	$effect(() => {
		message;
		stagedKey;
		untrack(() => {
			if (failureOf === "commit") {
				failure = null;
				failureOf = null;
			}
		});
	});

	const stage = (paths: string[]) => run("stage", ["add", "--", ...paths]);
	const unstage = (paths: string[]) => run("unstage", ["restore", "--staged", "--", ...paths]);
	const discard = async (e: GitEntry) =>
		(await confirmDialog(m.git_commit_discard_title({ path: e.path }), {
			description: e.x === "?" ? m.git_commit_discard_untracked() : m.git_commit_discard_tracked(),
			confirmLabel: m.git_source_control_discard(),
			destructive: true,
		})) &&
		(e.x === "?"
			? run("discard", ["clean", "-f", "--", e.path])
			: run("discard", ["checkout", "--", e.path]));

	/** Right-click on a changed file: what the row and its buttons do. */
	let menuFor = $state<{ e: GitEntry; group: string } | null>(null);
	let pointerMenu: PointerMenu | undefined = $state();

	async function openMenu(ev: MouseEvent, e: GitEntry, group: string) {
		ev.preventDefault();
		menuFor = { e, group };
		await tick();
		pointerMenu?.openAt(ev.clientX, ev.clientY);
	}

	let menuItems = $derived.by((): PointerMenuItem[] => {
		if (!menuFor) return [];
		const { e, group } = menuFor;
		const items: PointerMenuItem[] = [
			{ label: m.common_action_open(), run: () => openFile(worktreeId, e.path) },
		];
		if (busy) return items;
		if (group === "staged")
			items.push({ label: m.git_source_control_unstage(), run: () => void unstage([e.path]) });
		else if (group !== "conflicts")
			items.push(
				{ label: m.git_source_control_stage(), run: () => void stage([e.path]) },
				{ label: m.git_source_control_discard(), destructive: true, run: () => void discard(e) },
			);
		return items;
	});

	async function commit(amend = false) {
		if (!message.trim() && !amend) return toast.error(m.git_commit_write_message());
		const id = worktreeId;
		const next = await pending.run(gitKey, "commit", async () => {
			// Ask before git does: its answer is a wall of text with a shell recipe in it.
			if (await identityMissing(gitHere)) return "who";
			const sent = message;
			const args = ["commit", "-F", "-", ...(amend ? ["--amend"] : [])];
			if (await exec("commit", args, sent)) {
				// Words typed while git was at work are the next message, not this one.
				if (commitMessages.draft(id).message === sent)
					commitMessages.write(id, { message: "", instruction: "" });
				toast.success(amend ? m.git_commit_amended() : m.git_commit_committed());
			} else if (failure && isIdentityError(failure)) {
				failure = null;
				failureOf = null;
				return "who";
			}
		});
		if (next === "who") await askWho(amend);
	}

	/** Open the identity form with what git and `gh` already know. */
	async function askWho(amend: boolean) {
		who = { name: "", email: "", scope: "global", amend, saving: false, error: "" };
		const known = await readIdentity(gitHere);
		const gh = !known.name || !known.email ? await git.ghIdentity(worktreeId).catch(() => null) : null;
		// The reader may already be typing: only fill what is still empty.
		if (who) {
			who.name ||= known.name ?? gh?.name ?? "";
			who.email ||= known.email ?? gh?.email ?? "";
		}
	}

	async function saveWho() {
		if (!who || who.saving) return;
		const problem = identityProblem(who);
		if (problem) {
			who.error = problem;
			return;
		}
		who.saving = true;
		who.error = "";
		try {
			await saveIdentity(gitHere, who, who.scope);
		} catch (e) {
			who.saving = false;
			who.error = errText(e);
			return;
		}
		const amend = who.amend;
		who = null;
		await commit(amend);
	}

	async function primary() {
		if (!staged.length && (changes.length || untracked.length)) await run("stage", ["add", "-A"]);
		else if (staged.length) await commit();
		else if (behind > 0) await run("pull", ["pull", "--rebase"]);
		else if (ahead > 0 || !st?.upstream) await run("push", ["push"]);
	}

	type Primary = "stage" | "commit" | "pull" | "push" | "done";
	let primaryKind = $derived<Primary>(
		!staged.length && (changes.length || untracked.length)
			? "stage"
			: staged.length
				? "commit"
				: behind > 0
					? "pull"
					: ahead > 0 || !st?.upstream
						? "push"
						: "done",
	);
	let primaryLabel = $derived.by(() => {
		switch (primaryKind) {
			case "stage":
				return m.git_source_control_stage_all();
			case "commit":
				return m.git_commit_primary_commit();
			case "pull":
				return m.git_commit_primary_pull({ count: behind });
			case "push":
				return ahead ? m.git_commit_primary_push_count({ count: ahead }) : m.git_source_control_push();
			case "done":
				return m.git_commit_primary_up_to_date();
		}
	});

	async function toAgent(text: string) {
		const t = agents.tabsIn(worktreeId)[0];
		if (t) await agents.send(t.id, text);
		else await agents.launch(worktreeId, agents.defaultAgent, { prompt: text });
	}
</script>

<aside class="sc">
	{#if notRepo}
		<NotRepoState {worktreeId} />
	{:else}
		<div class="head">
			{#if st || !silent}<span class="branch mono">{st?.branch ?? "…"}</span>{/if}
			{#if silent}<span class="dim" role="status">{silent()}</span>{/if}
			{#if st?.base && st.base !== "HEAD"}<span class="dim">→ {st.base}</span>{/if}
			{#if st?.vs_base}<span class="dim">↑{st.vs_base.ahead} ↓{st.vs_base.behind}</span>{/if}
			<DropdownMenu align="end">
				{#snippet trigger()}<span class="more"><Ellipsis size={13} /></span>{/snippet}
				<DropdownMenuItem disabled={!!busy} onclick={() => commit(true)}>
					{m.git_source_control_amend_last_commit()}
				</DropdownMenuItem>
				<DropdownMenuItem disabled={!!busy} onclick={() => run("pull", ["pull", "--rebase"])}>
					{m.git_source_control_pull_rebase()}
				</DropdownMenuItem>
				<DropdownMenuItem disabled={!!busy} onclick={() => run("push", ["push"])}>
					{m.git_source_control_push()}
				</DropdownMenuItem>
				<DropdownMenuItem
					variant="destructive"
					disabled={!!busy}
					onclick={async () =>
						(await confirmDialog(m.git_commit_force_push_title(), {
							description: m.git_commit_force_push_body(),
							confirmLabel: m.git_commit_force_push_confirm(),
							destructive: true,
						})) && run("push", ["push", "--force-with-lease"])}
				>
					{m.git_source_control_force_push_with_lease()}
				</DropdownMenuItem>
				<DropdownMenuItem onclick={() => openDiff(worktreeId)}>
					{m.shell_commands_open_diff()}
				</DropdownMenuItem>
			</DropdownMenu>
		</div>

		{#if statusError && !silent}
			<p class="err status" role="alert">{statusError}</p>
		{/if}

		{#if st?.operation}
			<div class="conflict">
				<b>{operationText(st.operation)}</b>
				{#if conflicts.length}<span>{m.git_commit_conflicted_files({ count: conflicts.length })}</span>{/if}
				<div class="row-btns">
					<Button
						size="sm"
						onclick={() =>
							toAgent(
								// i18n-ignore: the prompt an agent reads
								`Resolve the git ${st!.operation} conflicts in: ${conflicts.map((c) => c.path).join(", ")}. Then stage the files and continue the ${st!.operation}.`,
							)}
					>
						{m.git_source_control_resolve_with_ai()}
					</Button>
					<Button
						size="sm"
						variant="ghost"
						disabled={!!busy}
						onclick={() => run("abort", [st!.operation!, "--abort"])}
					>
						{m.git_source_control_abort()}
					</Button>
				</div>
			</div>
		{/if}

		<div class="msg" role="presentation" onkeydown={(e) => e.key === "Enter" && primaryKey(e) && commit()}>
			<TextArea
				bind:value={() => message, (v) => commitMessages.write(worktreeId, { message: v })}
				placeholder={m.git_commit_message_placeholder({ key: kbd("cmd-enter") })}
				rows={3}
			/>
			{#if gen.phase === "running"}
				<span class="dim">
					{gen.agent ? m.git_commit_writing_with({ agent: gen.agent }) : m.git_commit_writing()}
				</span>
			{:else if gen.error}
				<span class="err">{commitErrorText(gen.error)}</span>
			{:else if commitNotice(gen)}
				<span class="dim">{commitNotice(gen)}</span>
			{/if}
			{#if hint.show}
				{#if showInstruction || instruction}
					<input
						class="atlas-field"
						aria-label={m.git_source_control_instruction_for_the_commit_message()}
						placeholder={m.git_source_control_e_g_mention_issue_72()}
						bind:value={() => instruction, (v) => commitMessages.write(worktreeId, { instruction: v })}
						onkeydown={(e) =>
							e.key === "Enter" && (e.preventDefault(), commitMessages.generate(worktreeId, instruction))}
					/>
				{:else}
					<button class="link" onclick={() => (showInstruction = true)}>
						{m.git_source_control_add_an_instruction()}
					</button>
				{/if}
			{/if}
			<div class="row-btns">
				<Button size="sm" disabled={!!busy || !st || primaryKind === "done"} onclick={primary}>
					{#snippet leading()}{#if busy && busy !== "ai"}<Spinner size={12} />{/if}{/snippet}
					{primaryLabel}
				</Button>
				{#if hint.show}
					{#if gen.phase === "running"}
						<Button size="sm" variant="ghost" onclick={() => commitMessages.cancel(worktreeId)}>
							{#snippet leading()}<Square size={12} />{/snippet}
							{m.git_source_control_stop()}
						</Button>
					{:else}
						<Button
							size="sm"
							variant="ghost"
							title={staged.length ? m.git_commit_write_from_staged() : m.git_commit_write_from_all()}
							data-tour="commit-ai"
							onclick={() => commitMessages.generate(worktreeId, instruction)}
						>
							{#snippet leading()}{#if message.trim() && gen.agent}<RefreshCw size={12} />{:else}<Sparkles
										size={12}
									/>{/if}{/snippet}
							{message.trim() && gen.agent ? m.git_commit_regenerate() : m.git_commit_generate()}
						</Button>
					{/if}
				{/if}
				<Button size="sm" variant="ghost" onclick={() => pr.openCreate(worktreeId)}>
					{#snippet leading()}<GitPullRequest size={12} />{/snippet}
					{m.git_source_control_pr()}
				</Button>
			</div>
		</div>

		{#if st && !st.operation}
			<!-- A card of its own per worktree: one's steps and left-out files are not another's. -->
			{#key worktreeId}
				<ShipCard
					{worktreeId}
					changed={`${st.branch} ${st.ab} ${st.entries.map((e) => e.x + e.y + e.path).join()}`}
					onran={refresh}
				/>
			{/key}
		{/if}

		{#if who}
			<form
				class="who"
				aria-label={m.git_source_control_who_are_you()}
				novalidate
				onsubmit={(e) => {
					e.preventDefault();
					void saveWho();
				}}
			>
				<b>{m.git_source_control_who_is_committing()}</b>
				<span class="dim">{m.git_source_control_git_puts_a_name_and()}</span>
				<label>
					{m.git_new_worktree_dialog_name()}
					<input
						class="atlas-field"
						autocomplete="name"
						placeholder={m.git_source_control_ada_lovelace()}
						bind:value={who.name}
					/>
				</label>
				<label>
					{m.git_source_control_e_mail()}
					<!-- i18n-ignore: an example address, not prose -->
					<input
						class="atlas-field"
						type="email"
						autocomplete="email"
						placeholder="you@example.com"
						bind:value={who.email}
					/>
				</label>
				<span class="dim" id="who-scope-label">{m.git_source_control_save_it_for()}</span>
				<Lazy
					load={() => import("./WhoScope.svelte")}
					props={{
						get value() {
							return who!.scope;
						},
						onchange: (scope: IdentityScope) => (who!.scope = scope),
					}}
				/>
				{#if who.error}<span class="err" role="alert">{who.error}</span>{/if}
				<div class="row-btns">
					<Button size="sm" type="submit" disabled={who.saving}>
						{#snippet leading()}{#if who?.saving}<Spinner size={12} />{/if}{/snippet}
						{who.amend ? m.git_commit_save_amend() : m.git_commit_save_commit()}
					</Button>
					<Button size="sm" variant="ghost" onclick={() => (who = null)}>{m.common_action_cancel()}</Button>
				</div>
			</form>
		{/if}

		{#if failure && problem}
			<div class="failure">
				<span class="ca-selectable">{problem.message}</span>
				{#if problem.details}
					<details>
						<summary>{m.common_details()}</summary>
						<pre class="ca-selectable">{problem.details}</pre>
					</details>
				{/if}
				<Button
					size="sm"
					variant="ghost"
					onclick={() => toAgent(`This git command failed. Fix the cause:\n\n${failure}`)}
				>
					{m.git_source_control_fix_with_ai()}
				</Button>
			</div>
		{/if}

		<!-- Only once git has answered: before that the list is not known to be empty. -->
		{#if st && !rows.length}<ArtNote scene="tree-clean" text={m.git_diff_view_no_changes()} />{/if}

		<VirtualList bind:this={vl} bind:scroller class="lists" items={rows} key={(r) => r.key} estimate={24}>
			{#snippet item(r)}
				{#if r.kind === "group"}
					<div class="group">
						<span>{r.title} <span class="dim">{r.list.length}</span></span>
						{#if r.group === "staged"}
							<button
								title={m.git_source_control_unstage_all()}
								disabled={!!busy}
								onclick={() => unstage(r.list.map((e) => e.path))}
							>
								<Minus size={12} />
							</button>
						{:else if r.group !== "conflicts"}
							<button
								title={m.git_source_control_stage_all()}
								disabled={!!busy}
								onclick={() => stage(r.list.map((e) => e.path))}
							>
								<Plus size={12} />
							</button>
						{/if}
					</div>
				{:else}
					{@const e = r.e}
					{@const code =
						r.group === "staged" ? e.x : r.group === "untracked" ? "U" : r.group === "conflicts" ? "!" : e.y}
					<div
						class="entry"
						role="button"
						tabindex="0"
						data-key={r.key}
						onclick={() => openFile(worktreeId, e.path)}
						oncontextmenu={(ev) => openMenu(ev, e, r.group)}
						onkeydown={(ev) => {
							if (ev.key === "Enter") return openFile(worktreeId, e.path);
							const to = ev.target === ev.currentTarget ? STEP[ev.key] : undefined;
							if (!to) return;
							ev.preventDefault();
							void stepEntry(r.key, to);
						}}
					>
						<span class="code {CODE_KIND[code] ?? 'modified'}">{code}</span>
						<PathText path={e.path} />
						{#if r.group === "staged"}
							<button
								title={m.git_source_control_unstage()}
								disabled={!!busy}
								onclick={(ev) => (ev.stopPropagation(), unstage([e.path]))}
							>
								<Minus size={12} />
							</button>
						{:else if r.group !== "conflicts"}
							<button
								title={m.git_source_control_discard()}
								disabled={!!busy}
								onclick={(ev) => (ev.stopPropagation(), discard(e))}
							>
								<Undo2 size={12} />
							</button>
							<button
								title={m.git_source_control_stage()}
								disabled={!!busy}
								onclick={(ev) => (ev.stopPropagation(), stage([e.path]))}
							>
								<Plus size={12} />
							</button>
						{/if}
					</div>
				{/if}
			{/snippet}
		</VirtualList>
	{/if}
	<PointerMenu bind:this={pointerMenu} items={menuItems} />
</aside>

<style>
	.sc {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		min-height: 0;
		font-size: 12.5px;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 8px 10px;
	}
	.branch {
		font-weight: 650;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.more {
		margin-left: auto;
		display: inline-flex;
	}
	.msg,
	.who,
	.conflict,
	.failure {
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 0 10px 10px;
	}
	.who {
		gap: 8px;
	}
	.conflict {
		padding-top: 8px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 10%, transparent);
	}
	.failure summary {
		cursor: pointer;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.failure pre {
		margin: 0;
		max-height: 160px;
		overflow: auto;
		font-size: 11px;
		white-space: pre-wrap;
		color: var(--ca-semantic-error);
	}
	.row-btns {
		display: flex;
		gap: 6px;
		flex-wrap: wrap;
	}
	.sc :global(.lists) {
		flex: 1;
	}
	.group {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 8px 10px 2px;
		font-size: 11px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	.entry {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 2px 10px;
	}
	.entry:hover {
		background: var(--ca-action-hover);
	}
	.code {
		width: 12px;
		font-weight: 700;
		font-size: 10.5px;
		color: var(--atlas-vcs-modified, var(--ca-semantic-warning));
	}
	.code.added {
		color: var(--atlas-vcs-added, var(--ca-semantic-success));
	}
	.code.deleted {
		color: var(--atlas-vcs-deleted, var(--ca-semantic-error));
	}
	.code.renamed {
		color: var(--atlas-vcs-renamed, var(--ca-semantic-info));
	}
	/* Not `conflict`: that is the operation banner above, with its own box and padding. */
	.code.clash {
		color: var(--ca-semantic-error);
	}
	button {
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
		display: inline-flex;
		padding: 2px;
	}
	.entry button {
		opacity: 0;
	}
	.entry:hover button {
		opacity: 1;
	}
	.entry:hover button:disabled,
	.group button:disabled {
		opacity: 0.4;
	}
	.status {
		margin: 0;
		padding: 0 10px 8px;
	}
	.mono {
		font-family: var(--mono);
	}
	.err {
		font-size: 11px;
		color: var(--ca-semantic-error);
	}
	.link {
		align-self: flex-start;
		padding: 0;
		font-size: 11px;
		color: var(--ca-text-secondary);
		text-decoration: underline;
	}
	.dim {
		color: var(--ca-text-secondary);
		font-weight: 400;
		font-size: 11.5px;
	}
	.who label {
		display: flex;
		flex-direction: column;
		gap: 3px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
