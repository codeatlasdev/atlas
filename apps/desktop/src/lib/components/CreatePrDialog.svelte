<script lang="ts">
	import { Button, Checkbox, Dialog, Spinner, TextArea, TextField } from "@codeatlasdev/ui";
	import { Sparkles } from "@lucide/svelte";
	import { api, git, errText } from "#lib/api.ts";
	import { errorToast } from "#lib/gitToast.ts";
	import Rich from "#lib/i18n/Rich.svelte";
	import { host } from "#lib/host.ts";
	import { pr, type PrDraft } from "#lib/stores/pr.svelte.ts";
	import { pending } from "#lib/stores/pending.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const EMPTY: PrDraft = { title: "", body: "", draft: false };

	let open = $derived(!!pr.createFor);
	let id = $derived(pr.createFor ?? "");
	/** Kept per worktree until the PR exists: closing the dialog or a failure loses nothing typed. */
	let form = $derived(pr.drafts[id] ?? EMPTY);
	let key = $derived(`prCreate:${id}`);
	let busy = $derived(pending.label(key));

	function write(wid: string, patch: Partial<PrDraft>) {
		if (wid) pr.drafts[wid] = { ...(pr.drafts[wid] ?? EMPTY), ...patch };
	}

	$effect(() => {
		const wid = pr.createFor;
		if (!wid) return;
		void git.status(wid).then((s) => {
			const base = s.base.replace(/^origin\//, "");
			if (pr.drafts[wid]?.base === undefined) write(wid, { base: base === "HEAD" ? "" : base });
		});
		void pr.checkAuth(wid);
	});

	function generate() {
		const wid = id;
		const before = form;
		return pending.run(key, "ai", async () => {
			try {
				const b = before.base ? `origin/${before.base}` : "HEAD~1";
				const log = await git.run(wid, ["log", "--oneline", `${b}..HEAD`]);
				const diff = await git.run(wid, ["diff", "--no-color", `${b}...HEAD`]);
				const r = await host.exec(
					ws.worktree(wid)!.path,
					[
						"omp",
						"-p",
						"--no-session",
						// i18n-ignore: the prompt an agent reads
						`Write a GitHub pull request for these commits. First line: the title. Then a blank line, then a markdown body.\n\nCommits:\n${log.stdout}\n\nDiff:\n${diff.stdout.slice(0, 60_000)}`,
					],
					{ timeout_ms: 90_000 },
				);
				if (r.code !== 0) throw r.stderr || "omp failed";
				const [t, ...rest] = r.stdout.trim().split("\n");
				// A field typed into while the agent was writing keeps what was typed.
				const now = pr.drafts[wid] ?? EMPTY;
				if (now.title === before.title) write(wid, { title: t.replace(/^#+\s*/, "") });
				if (now.body === before.body) write(wid, { body: rest.join("\n").trim() });
			} catch (e) {
				errorToast(m.git_create_pr_dialog_generate_failed(), errText(e));
			}
		});
	}

	function create() {
		const wid = id;
		const { title, body, base = "", draft } = form;
		if (!title.trim()) return;
		return pending.run(key, "create", async () => {
			if (!(await pr.create(wid, { title, body, base, draft }))) return;
			delete pr.drafts[wid];
			if (pr.createFor === wid) pr.createFor = null;
		});
	}

	function signIn() {
		pr.createFor = null;
		pr.signIn(id);
	}
</script>

<Dialog
	{open}
	onOpenChange={(o) => !o && (pr.createFor = null)}
	title={m.git_create_pr_dialog_create_pull_request()}
	size="lg"
>
	{#if pr.ghUnusable}
		{#if pr.auth === "not-installed"}
			<p><Rich parts={m.git_create_pr_dialog_cli_not_installed.parts()} tags={{ code: "code" }} /></p>
			<Button onclick={() => api.openUrl("https://cli.github.com")}>
				{m.git_create_pr_dialog_install_github_cli()}
			</Button>
		{:else}
			<p>{m.git_create_pr_dialog_github_cli_is_not_signed()}</p>
			<Button onclick={signIn}>{m.git_create_pr_dialog_sign_in_with_gh()}</Button>
		{/if}
	{:else}
		<div class="form">
			<TextField
				label={m.git_create_pr_dialog_title()}
				bind:value={() => form.title, (title) => write(id, { title })}
			/>
			<TextArea
				label={m.git_create_pr_dialog_description()}
				bind:value={() => form.body, (body) => write(id, { body })}
				rows={10}
			/>
			<TextField
				label={m.git_create_pr_dialog_base_branch()}
				bind:value={() => form.base ?? "", (base) => write(id, { base })}
				placeholder={m.git_create_pr_dialog_repository_default()}
			/>
			<Checkbox
				bind:checked={() => form.draft, (draft) => write(id, { draft })}
				label={m.git_create_pr_dialog_draft()}
			/>
		</div>
	{/if}
	{#snippet actions()}
		<Button variant="ghost" disabled={!!busy} onclick={generate}>
			{#snippet leading()}{#if busy === "ai"}<Spinner size={12} />{:else}<Sparkles size={12} />{/if}{/snippet}
			{m.git_create_pr_dialog_generate_with_ai()}
		</Button>
		<Button variant="ghost" onclick={() => (pr.createFor = null)}>{m.common_action_cancel()}</Button>
		<Button disabled={!form.title.trim() || !!busy || pr.ghUnusable} onclick={create}>
			{#snippet leading()}{#if busy === "create"}<Spinner size={12} />{/if}{/snippet}
			{m.git_create_pr_dialog_create()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
</style>
