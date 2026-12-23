<script lang="ts">
	/**
	 * TaskReview — what a person looks at before trusting a finished task: its branch and pull request, the gate's
	 * exit code as the server saw it, the files and their lines, the captures, and a change to `.atlas/crew.yaml`
	 * (which steers the next task on the repository, so it is the one thing a reviewer must not miss).
	 */
	import { GitBranch, GitPullRequest, ShieldAlert } from "@lucide/svelte";
	import type { TaskReview } from "#lib/crew.ts";
	import { gateVerdict, hiddenFiles, lines } from "./taskReview.ts";
	import WatchPr from "#lib/crew/prs/WatchPr.svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import CaptureGallery from "./CaptureGallery.svelte";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		review: TaskReview;
		/** Which task, crewmate and server the captures are fetched from. */
		taskId: string;
		crewmateId: string;
		hostKey: string;
		/** The crewmate, for the Watch switch of a finished task's pull request (on a server that has it). */
		watcher?: Crewmate;
	}

	let { review, taskId, crewmateId, hostKey, watcher }: Props = $props();

	const verdict = $derived(review.gate ? gateVerdict(review.gate) : null);
	const profileText = $derived(
		review.profile?.status === "added"
			? m.crew_chat_task_review_profile_added()
			: review.profile?.status === "deleted"
				? m.crew_chat_task_review_profile_deleted()
				: m.crew_chat_task_review_profile_changed(),
	);
</script>

<section class="review" aria-label={m.crew_chat_task_review_title()}>
	<h4>{m.crew_chat_task_review_title()}</h4>
	{#if review.profile}
		<p class="profile" role="note">
			<ShieldAlert size={13} aria-hidden="true" />
			<span>{profileText}{review.profile.fields.length ? ` (${review.profile.fields.join(", ")})` : ""}</span>
			<span class="muted">{m.crew_chat_task_review_profile_note()}</span>
		</p>
	{/if}
	<ul class="facts">
		{#if review.branch}
			<li title={m.crew_chat_task_review_branch()}>
				<GitBranch size={13} aria-label={m.crew_chat_task_review_branch()} /> <code>{review.branch}</code>
			</li>
		{/if}
		{#if review.pr_url}
			<li title={m.crew_chat_task_review_pull_request()}>
				<GitPullRequest size={13} aria-label={m.crew_chat_task_review_pull_request()} />
				<a href={review.pr_url} target="_blank" rel="noreferrer noopener">{review.pr_url}</a>
			</li>
		{/if}
		{#if verdict && review.gate}
			<li class="gate" data-verdict={verdict.kind}>
				{#if verdict.kind === "passed"}
					{m.crew_chat_task_review_gate_passed()}
				{:else if verdict.kind === "failed"}
					{m.crew_chat_task_review_gate_failed({ code: verdict.code })}
				{:else if verdict.kind === "running"}
					{m.crew_chat_task_review_gate_running()}
				{:else if verdict.kind === "error"}
					{m.crew_chat_task_review_gate_error({ reason: verdict.reason })}
				{:else if verdict.kind === "not_run"}
					{m.crew_chat_task_review_gate_not_run()}
				{:else}
					{m.crew_chat_task_review_gate_ended()}
				{/if}
				<code>{review.gate.command}</code>
			</li>
		{/if}
		{#if review.captures?.length}
			<li class="captures">
				{m.crew_chat_task_review_captures({ count: review.captures.length })}
				<CaptureGallery captures={review.captures} {taskId} {crewmateId} {hostKey} />
			</li>
		{/if}
	</ul>
	{#if watcher && review.pr_url}
		<WatchPr url={review.pr_url} crewmate={watcher} {hostKey} />
	{/if}
	{#if review.files_total > 0}
		<details>
			<summary>
				{m.crew_chat_task_review_files({ count: review.files_total })}
				<span class="muted">{lines(review.additions, review.deletions)}</span>
			</summary>
			<ul class="files">
				{#each review.files ?? [] as f (f.path)}
					<li><code>{f.path}</code> <span class="muted">{lines(f.additions, f.deletions)}</span></li>
				{/each}
				{#if hiddenFiles(review) > 0}
					<li class="muted">{m.crew_chat_task_review_files_more({ count: hiddenFiles(review) })}</li>
				{/if}
			</ul>
		</details>
	{/if}
</section>

<style>
	.review {
		max-width: 72%;
		width: fit-content;
		margin-top: 6px;
		padding: 10px 14px;
		border-radius: 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		font-size: 12.5px;
		color: var(--ca-text-primary);
	}
	h4 {
		margin: 0 0 6px;
		font-size: 11px;
		font-weight: 600;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--ca-text-secondary);
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	.facts li {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 2px 0;
		word-break: break-all;
	}
	.facts li.captures {
		display: block;
		word-break: normal;
	}
	.files {
		margin-top: 4px;
		max-height: 180px;
		overflow-y: auto;
	}
	.files li {
		padding: 1px 0;
		word-break: break-all;
	}
	code {
		font-family: var(--font-mono, ui-monospace, monospace);
		font-size: 11.5px;
	}
	.muted {
		color: var(--ca-text-secondary);
	}
	.profile {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		margin: 0 0 6px;
		padding: 6px 8px;
		border-radius: 8px;
		background: color-mix(in oklab, var(--ca-status-warning, #d9a400) 14%, transparent);
	}
	.gate[data-verdict="failed"],
	.gate[data-verdict="not_run"],
	.gate[data-verdict="error"] {
		color: var(--ca-status-danger, #c0392b);
	}
	summary {
		cursor: default;
		padding: 2px 0;
	}
	a {
		color: var(--ca-brand-main);
	}
</style>
