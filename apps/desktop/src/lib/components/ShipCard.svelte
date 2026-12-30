<!--
	"Commit, push & PR" where the changes are shown: what it will do in words before the press, each step's result after,
	and the pull request's link at the end. On the default or a protected branch it makes a branch first.
-->
<script lang="ts">
	import { Check, ExternalLink, GitPullRequest, X } from "@lucide/svelte";
	import { Button, Spinner } from "@codeatlasdev/ui";
	import { untrack } from "svelte";
	import { api, errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { proposeName, typedNames } from "#lib/branchName.ts";
	import { commitMessages } from "#lib/stores/commitMessage.svelte.ts";
	import { pr } from "#lib/stores/pr.svelte.ts";
	import { ship, shipFacts, stepsOf, type Done, type ShipFacts, type Step } from "#lib/stores/ship.ts";

	let {
		worktreeId,
		changed,
		onran,
	}: {
		worktreeId: string;
		/** Moves with the git status: the facts are read again. */
		changed: string;
		onran: () => void;
	} = $props();

	let facts = $state.raw<ShipFacts | null>(null);
	let results = $state<Partial<Record<Step, Done>>>({});
	/** The steps of the run under way or just ended; before a run, the ones there are to do. */
	let asked = $state.raw<Step[]>();
	let running = $state(false);
	let name = $state(untrack(() => typedNames.get(`ship:${worktreeId}`)));
	const known = new Map<string, boolean>();

	$effect(() => {
		void changed;
		const id = worktreeId;
		if (untrack(() => running)) return;
		void shipFacts(pr.runner(id, 15_000), known).then(
			(f) => (facts = f),
			() => (facts = null),
		);
	});

	const message = $derived(commitMessages.draft(worktreeId).message.trim());
	const branch = $derived(name ?? proposeName(message.split("\n")[0] ?? ""));
	const steps = $derived(asked ?? (facts ? stepsOf(facts) : []));
	const failed = $derived(Object.values(results).find((r) => !r.ok));
	const link = $derived(results.pr?.ok ? results.pr.detail : undefined);

	const words: Record<Step, (f: ShipFacts) => string> = {
		branch: (f) =>
			m.git_ship_step_branch({ name: branch || m.git_ship_branch_hint(), protected: f.branch || "HEAD" }),
		commit: (f) => m.git_ship_step_commit({ count: f.files }),
		push: (f) => m.git_ship_step_push({ remote: f.remote }),
		pr: (f) => m.git_ship_step_pr({ base: f.base }),
	};

	/** The message written, else one the person's agent writes now. */
	async function written(): Promise<string> {
		const id = worktreeId;
		if (!commitMessages.draft(id).message.trim()) {
			await commitMessages.generate(id);
			await new Promise<void>((resolve) => {
				const stop = $effect.root(() => {
					$effect(() => {
						if (commitMessages.run(id).phase === "running") return;
						resolve();
						queueMicrotask(() => stop());
					});
				});
			});
		}
		return commitMessages.draft(id).message.trim();
	}

	async function run() {
		const id = worktreeId;
		const git = pr.runner(id, 120_000);
		running = true;
		results = {};
		try {
			// Read again at the press: a branch switched in a terminal meanwhile is the one that counts.
			const now = await shipFacts(git);
			if (!now) return;
			facts = now;
			asked = stepsOf(now);
			const sent = message;
			const ok = await ship(git, now, branch, written, (d) => (results[d.step] = d));
			if (ok || results.commit?.ok) {
				if (commitMessages.draft(id).message.trim() === sent) commitMessages.write(id, { message: "" });
			}
			if (ok) pr.lookup(id);
		} catch (e) {
			results[asked?.[0] ?? "push"] = { step: asked?.[0] ?? "push", ok: false, detail: errText(e) };
		} finally {
			running = false;
			onran();
		}
	}
</script>

{#if facts && (facts.files || !facts.needsBranch || asked)}
	<section class="ship" aria-label={m.git_ship_button()}>
		{#if facts.needsBranch && !asked}
			<p class="note">{m.git_ship_protected({ branch: facts.branch || "HEAD" })}</p>
			<label>
				<span>{m.project_chat_where_branch()}</span>
				<input
					class="atlas-field"
					spellcheck="false"
					autocapitalize="off"
					value={branch}
					placeholder={m.git_ship_branch_hint()}
					oninput={(e) => typedNames.set(`ship:${worktreeId}`, (name = e.currentTarget.value))}
				/>
			</label>
		{/if}
		<ol>
			{#each steps as step (step)}
				{@const done = results[step]}
				<li class:failed={done && !done.ok}>
					<span class="mark" aria-hidden="true">
						{#if done?.ok}<Check size={12} />{:else if done}<X
								size={12}
							/>{:else if running && !failed && steps.find((s) => !results[s]) === step}<Spinner
								size={11}
							/>{:else}·{/if}
					</span>
					<span>{words[step](facts)}</span>
				</li>
			{/each}
		</ol>
		{#if failed}
			<p class="error" role="alert">
				{failed.detail || m.git_commit_write_message()}
			</p>
			<p class="note">{m.git_ship_go_on()}</p>
		{/if}
		{#if link}
			<button type="button" class="link" onclick={() => void api.openUrl(link)}>
				<ExternalLink size={12} aria-hidden="true" />
				{link}
			</button>
		{:else}
			<Button size="sm" disabled={running} onclick={() => void run()}>
				{#snippet leading()}{#if running}<Spinner size={12} />{:else}<GitPullRequest
							size={12}
						/>{/if}{/snippet}
				{failed ? m.common_action_retry() : m.git_ship_button()}
			</Button>
		{/if}
	</section>
{/if}

<style>
	.ship {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 6px;
		min-width: 0;
		padding: 8px 10px;
		border-top: 0.5px solid var(--ca-outline-subtle);
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	ol {
		display: flex;
		flex-direction: column;
		gap: 2px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: baseline;
		gap: 6px;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	.mark {
		display: inline-flex;
		flex: none;
		justify-content: center;
		width: 12px;
	}
	li.failed,
	.error {
		color: var(--ca-semantic-error);
	}
	label {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		min-width: 0;
	}
	input {
		flex: 1;
		min-width: 0;
		font-size: 12px;
	}
	p {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.error {
		max-height: 90px;
		overflow: auto;
		white-space: pre-wrap;
	}
	.link {
		max-width: 100%;
		padding: 0;
		border: 0;
		background: none;
		font: inherit;
		color: var(--ca-brand-main);
		overflow-wrap: anywhere;
		text-align: left;
	}
</style>
