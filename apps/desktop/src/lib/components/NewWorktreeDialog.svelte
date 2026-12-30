<script lang="ts">
	import { untrack } from "svelte";
	import {
		Button,
		Checkbox,
		Collapsible,
		Combobox,
		Dialog,
		Select,
		TextField,
		TextArea,
		toast,
	} from "@codeatlasdev/ui";
	import { api, errText } from "#lib/api.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { host } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { discardGuard } from "#lib/discardGuard.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import RunOn from "#lib/computers/RunOn.svelte";
	import { cannotStart, runOn } from "#lib/computers/runOn.ts";

	const ADD = "__add__";
	const PR_URL = /^https:\/\/github\.com\/[^/]+\/[^/]+\/pull\/(\d+)/;
	const ISSUE_URL = /^https:\/\/github\.com\/[^/]+\/[^/]+\/issues\/(\d+)/;

	let repoId = $state("");
	let name = $state("");
	let agent = $state("omp");
	let prompt = $state("");
	let branch = $state("");
	let base = $state("");
	let runSetup = $state(true);
	let refs = $state<string[]>([]);
	let busy = $state(false);

	const clock = useNow(1000);
	/** One entry per project: a copy on another computer is chosen with `Run on`, not listed twice. */
	let repos = $derived(
		store.sorted.filter(
			(p) =>
				!p.parent &&
				(p.id === repoId ||
					!computers.elsewhere(p.computer) ||
					!store.projects.some(
						(q) =>
							!q.parent &&
							q.id !== p.id &&
							!computers.elsewhere(q.computer) &&
							(p.remote ? q.remote === p.remote : q.name === p.name),
					)),
		),
	);
	const run = $derived(runOn(repoId, store.projects, computers.list, computers.remembered, clock.now));
	/** The project the worktree is made in: the copy on the computer chosen. */
	const target = $derived(run.shown ? run.chosen?.project?.id : repoId);
	const problem = $derived(cannotStart(run));
	let agentOptions = $derived([
		...agents.list.filter((a) => a.installed).map((a) => ({ value: a.id, label: a.label })),
		{ value: "blank", label: m.git_new_worktree_dialog_blank_terminal() },
	]);

	/** What was submitted and failed to become a worktree: the next open shows it again. */
	const failed: ReturnType<typeof fields>[] = [];
	const fields = () => ({ repoId, name, agent, prompt, branch, base, runSetup });
	/** Counts the opens: a create of an earlier one, still reading its issue, is void. */
	let opened = 0;

	// Only opening resets: a project refresh while somebody types must not.
	$effect(() => {
		if (!worktrees.newDialog.open) return;
		untrack(() => {
			opened++;
			busy = false;
			({ repoId, name, agent, prompt, branch, base, runSetup } = failed.pop() ?? {
				repoId:
					worktrees.newDialog.repoId ?? store.current?.parent ?? store.current?.id ?? repos[0]?.id ?? "",
				name: "",
				agent: agents.defaultAgent,
				prompt: "",
				branch: "",
				base: "",
				runSetup: true,
			});
		});
	});

	const dismiss = discardGuard(
		() => !!(name.trim() || prompt.trim() || branch.trim() || base.trim()),
		(v) => (worktrees.newDialog.open = v),
	);

	$effect(() => {
		const id = repoId;
		refs = [];
		if (id && id !== ADD && worktrees.newDialog.open)
			api
				.gitRefs(id)
				.then((r) => (refs = r))
				.catch(() => {});
	});

	async function pickRepo(v: string) {
		if (v !== ADD) {
			repoId = v;
			return;
		}
		const dir = await api.pickPath({ directory: true, title: m.git_new_worktree_dialog_add_project_title() });
		if (typeof dir !== "string") return;
		try {
			const p = await api.add(dir);
			await store.refresh();
			repoId = p.id;
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function create() {
		if (!repoId || repoId === ADD || busy || problem || !target) return;
		busy = true;
		const mine = opened;
		const typed = fields();
		const at = target;
		let pr: number | undefined;
		let n = name.trim();
		let p = prompt.trim();
		const prm = n.match(PR_URL);
		const ism = n.match(ISSUE_URL);
		if (prm) {
			pr = Number(prm[1]);
			n = "";
		} else if (ism) {
			const root = store.projects.find((x) => x.id === at)?.root ?? "";
			const r = await host
				.exec(root, ["gh", "issue", "view", ism[1], "--json", "title,body"])
				.catch(() => null);
			if (r?.code === 0) {
				const issue = JSON.parse(r.stdout) as { title: string; body: string };
				n = issue.title;
				if (!p) p = `Work on GitHub issue #${ism[1]}: ${issue.title}\n\n${issue.body}`;
			} else n = `issue-${ism[1]}`;
		}
		// Cancelled (or discarded) while the issue was being read: nothing is created.
		await dismiss.answered();
		if (!worktrees.newDialog.open || mine !== opened) return;
		worktrees.newDialog.open = false;
		busy = false;
		const id = await worktrees.create({
			repoId: at,
			name: n,
			pr,
			branch: branch.trim() || undefined,
			base: base.trim() || undefined,
			runSetup,
			agent,
			prompt: p || undefined,
		});
		if (id) return;
		failed.push(typed);
		// A dialog opened since keeps its own words; this one comes back at the next open.
		worktrees.newDialog.open = true;
	}
</script>

<Dialog
	bind:open={() => worktrees.newDialog.open, dismiss.set}
	title={m.git_new_worktree_dialog_new_worktree()}
	size="md"
>
	<form
		class="form"
		onsubmit={(e) => {
			e.preventDefault();
			void create();
		}}
	>
		<Combobox
			label={m.git_new_worktree_dialog_project()}
			value={repoId}
			options={[
				...repos.map((r) => ({ value: r.id, label: r.name })),
				{ value: ADD, label: m.git_new_worktree_dialog_add_new_project() },
			]}
			onchange={(v) => typeof v === "string" && pickRepo(v)}
		/>
		<RunOn r={run} projectId={repoId} />
		<TextField
			label={m.git_new_worktree_dialog_name()}
			bind:value={name}
			placeholder={m.git_new_worktree_dialog_leave_blank_for_a_random()}
			description={m.git_new_worktree_dialog_a_github_pr_or_issue()}
		/>
		<Select
			label={m.git_new_worktree_dialog_agent()}
			value={agent}
			options={agentOptions}
			onchange={(v) => (agent = v)}
		/>
		{#if agent !== "blank"}
			<TextArea
				label={m.git_new_worktree_dialog_prompt()}
				bind:value={prompt}
				placeholder={m.git_new_worktree_dialog_optional_first_message_to_the()}
				rows={3}
			/>
		{/if}
		<Collapsible title={m.git_new_worktree_dialog_advanced()}>
			<div class="adv">
				<TextField
					label={m.git_new_worktree_dialog_branch_name()}
					bind:value={branch}
					placeholder={m.git_new_worktree_dialog_derived_from_the_name()}
				/>
				<Combobox
					label={m.git_new_worktree_dialog_base_ref()}
					value={base}
					placeholder={m.git_new_worktree_dialog_origin_default_branch()}
					options={refs.map((r) => ({ value: r, label: r }))}
					onchange={(v) => typeof v === "string" && (base = v)}
				/>
				<Checkbox
					bind:checked={runSetup}
					label={m.git_new_worktree_dialog_run_setup_script_worktree_setup()}
				/>
			</div>
		</Collapsible>
		<button type="submit" hidden aria-hidden="true"></button>
	</form>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (worktrees.newDialog.open = false)}>
			{m.common_action_cancel()}
		</Button>
		<Button disabled={!repoId || repoId === ADD || busy || !!problem} onclick={create}>
			{m.git_create_pr_dialog_create()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.form,
	.adv {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.adv {
		padding-top: 8px;
	}
</style>
