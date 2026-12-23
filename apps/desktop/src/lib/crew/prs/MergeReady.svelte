<script lang="ts">
	/**
	 * MergeReady — the pull requests of one `merge_ready` entry: each with its title, crewmate, gate and checks, a Merge of its
	 * own and Merge all. The merge is always this press; the row then says queued, merging, merged or why not.
	 */
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { AttentionEntry } from "#lib/crew/attention.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { mergeable, mergeInOrder, type MergeState, type ReadyPr } from "./prs.ts";
	import { blockedText } from "./prText.ts";

	let { hostKey, entry }: { hostKey: string; entry: AttentionEntry } = $props();

	const prs = $derived(entry.prs ?? []);
	const ready = $derived(mergeable(prs));
	let states = $state<Record<string, MergeState>>({});
	let busy = $state(false);

	async function merge(which: ReadyPr[]) {
		if (busy) return;
		busy = true;
		const merged = await mergeInOrder(hostKey, which, (url, s) => (states[url] = s));
		busy = false;
		if (merged > 0) toast.success(m.crew_prs_done({ count: merged }));
		await crew.loadAttention(hostKey);
	}

	/** Ask GitHub about them again (the server re-reads every candidate), then read the list. */
	async function retry(url: string) {
		if (busy) return;
		busy = true;
		try {
			await hostCall("crew_prs_ready", hostKey ? { host: hostKey } : {});
			delete states[url];
			await crew.loadAttention(hostKey);
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	async function dismiss() {
		try {
			for (const p of prs) {
				await hostCall("crew_attention_dismiss", {
					...(hostKey ? { host: hostKey } : {}),
					id: p.crewmateId,
					task: p.taskId,
				});
			}
			await crew.loadAttention(hostKey);
		} catch (e) {
			toast.error(errText(e));
		}
	}

	function stateText(s: MergeState): string {
		switch (s.state) {
			case "queued":
				return m.crew_prs_queued();
			case "merging":
				return m.crew_prs_merging();
			case "merged":
				return m.crew_prs_merged();
			case "enqueued":
				return m.crew_prs_enqueued();
			case "blocked":
				return blockedText(s.code, s.detail);
		}
	}

	function facts(p: ReadyPr): string {
		return [
			`#${p.number}`,
			p.crewmateName,
			p.gate === "passed" ? m.crew_prs_gate_passed() : "",
			p.checks ? m.crew_prs_checks({ count: p.checks }) : "",
		]
			.filter(Boolean)
			.join(" · ");
	}
</script>

<div class="prs">
	<ul>
		{#each prs as p (p.url)}
			{@const state = states[p.url]}
			{@const unreachable = (state?.state === "blocked" ? state.code : p.blocker?.code) === "unreachable"}
			<li>
				<div class="what">
					<a href={p.url} target="_blank" rel="noreferrer noopener">{p.title || p.url}</a>
					<span class="facts">{facts(p)}</span>
					{#if state || p.blocker}
						<span class="state" data-state={state?.state ?? "blocked"} role="status">
							{state ? stateText(state) : blockedText(p.blocker!.code, p.blocker!.detail)}
						</span>
					{/if}
				</div>
				{#if unreachable}
					<Button size="sm" variant="ghost" disabled={busy} onclick={() => void retry(p.url)}>
						{m.common_action_retry()}
					</Button>
				{:else if !p.canMerge}
					<Button size="sm" variant="ghost" href={p.url} target="_blank" rel="noreferrer noopener">
						{m.crew_prs_on_github()}
					</Button>
				{:else if !p.blocker && state?.state !== "merged" && state?.state !== "enqueued"}
					<Button size="sm" variant="ghost" disabled={busy} onclick={() => void merge([p])}>
						{m.crew_prs_merge()}
					</Button>
				{/if}
			</li>
		{/each}
	</ul>
	<div class="all">
		{#if ready.length > 1}
			<Button size="sm" loading={busy} disabled={busy} onclick={() => void merge(ready)}>
				{m.crew_prs_merge_all()}
			</Button>
		{/if}
		<Button size="sm" variant="ghost" disabled={busy} onclick={() => void dismiss()}>
			{m.crew_prs_dismiss()}
		</Button>
	</div>
</div>

<style>
	.prs {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
	}
	.what {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1;
		overflow-wrap: anywhere;
	}
	a {
		color: var(--ca-text-primary);
		font-size: 13px;
	}
	.facts,
	.state {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
	.state[data-state="blocked"] {
		color: var(--ca-semantic-warning);
	}
	.all {
		display: flex;
		gap: 6px;
	}
</style>
