<!--
  A crew server's organization memory (#699), in Settings > Atlas Crew: the records crewmates proposed and you wrote,
  who wrote each (the crewmate and its task, hostd's word), what waits for your decision, and who may write where.
  Approving a record a stranger's text led to does not make it trusted: it stays marked, and crewmates read it as
  untrusted text. The state and the commands are in `crew/knowledge.svelte.ts`; hostd is the only writer.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Spinner } from "@codeatlasdev/ui";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { CrewKnowledge } from "#lib/crew/knowledge.svelte.ts";
	import {
		KINDS,
		MAX_TEXT_BYTES,
		MODES,
		STATUSES,
		byteLength,
		confidenceLabel,
		inStatus,
		kindLabel,
		modeLabel,
		scopeLabel,
		sourceLine,
		type KnowledgeRecord,
		type KnowledgeStatus,
		type ScopeKind,
		type WriteMode,
	} from "#lib/crew/knowledge.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, knowledge: given }: { hostKey: string; knowledge?: CrewKnowledge } = $props();

	// Made once per card (see BrowsersRow): it holds the reads in flight and dies with the card.
	// svelte-ignore state_referenced_locally
	const k = given ?? new CrewKnowledge(hostKey);

	let tab = $state<KnowledgeStatus>("pending");
	let editing = $state<string | null>(null);
	let draft = $state("");
	let newScope = $state("crew");
	let newText = $state("");

	const data = $derived(k.data);
	const shown = $derived(data ? inStatus(data.records, tab) : []);
	const names = (id: string) =>
		crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === id)?.name;
	const tabLabel = (s: KnowledgeStatus) =>
		({
			pending: m.crew_knowledge_tab_pending,
			active: m.crew_knowledge_tab_active,
			retracted: m.crew_knowledge_tab_retracted,
		})[s]({
			count: data?.counts[s] ?? 0,
		});
	const empty = $derived(
		{
			pending: m.crew_knowledge_empty_pending,
			active: m.crew_knowledge_empty_active,
			retracted: m.crew_knowledge_empty_retracted,
		}[tab](),
	);

	onMount(() => void k.load());
	// An agent added or retracted something, or another client decided: the server said so.
	$effect(() => {
		void crew.knowledgeRevision;
		if (crew.knowledgeRevision > 0) void k.load();
	});

	function startEdit(r: KnowledgeRecord) {
		editing = r.id;
		draft = r.text;
	}

	async function saveEdit(r: KnowledgeRecord) {
		// Rewriting makes the owner its author and clears the taint: say so before it happens.
		if (r.taint) {
			const ok = await confirmDialog(m.crew_knowledge_edit_tainted_confirm(), {
				confirmLabel: m.crew_knowledge_edit_tainted_action(),
				destructive: true,
			});
			if (!ok) return;
		}
		if (await k.rewrite(r.id, draft)) editing = null;
	}

	async function remove(r: KnowledgeRecord) {
		const ok = await confirmDialog(m.crew_knowledge_delete_confirm(), {
			confirmLabel: m.common_action_delete(),
			destructive: true,
		});
		if (ok) await k.decide(r.id, "delete");
	}

	async function add() {
		if (await k.add(newScope, newText)) newText = "";
	}

	const dateOf = (secs: number) => dateTime(secs * 1000, { dateStyle: "medium" });
</script>

{#if k.supported}
	<Group title={m.crew_knowledge_title()} description={m.crew_knowledge_description()}>
		{#if k.loading && !data}
			<Row id="crew-knowledge-{hostKey}" label={m.crew_knowledge_loading()}><Spinner size={14} /></Row>
		{:else if data}
			{#if data.policy.error}
				<p class="warn" role="alert">{m.crew_knowledge_policy_error({ error: data.policy.error })}</p>
			{/if}

			<div class="tabs" role="tablist" aria-label={m.crew_knowledge_tabs_label()}>
				{#each STATUSES as s (s)}
					<button
						type="button"
						role="tab"
						class="tab"
						class:on={tab === s}
						aria-selected={tab === s}
						onclick={() => (tab = s)}
					>
						{tabLabel(s)}
					</button>
				{/each}
			</div>

			<ul class="records" data-testid="knowledge-records">
				{#each shown as r (r.id)}
					<li class="record" class:stranger={r.taint !== undefined} data-testid="knowledge-record">
						<div class="scope">{scopeLabel(r.scope, data.scopes)}</div>
						{#if editing === r.id}
							<textarea class="text-field" bind:value={draft} aria-label={m.crew_knowledge_text_label()}
							></textarea>
							<span class="meta">
								{m.crew_knowledge_bytes_left({ left: MAX_TEXT_BYTES - byteLength(draft) })}
							</span>
							<div class="actions">
								<Button
									size="sm"
									disabled={k.busy || byteLength(draft) === 0 || byteLength(draft) > MAX_TEXT_BYTES}
									onclick={() => void saveEdit(r)}
								>
									{m.common_action_save()}
								</Button>
								<Button size="sm" variant="ghost" onclick={() => (editing = null)}>
									{m.common_action_cancel()}
								</Button>
							</div>
						{:else}
							<p class="text">{r.text}</p>
							<div class="meta">{sourceLine(r, names)}</div>
							{#if r.resetReason}
								<div class="meta flag">
									{r.resetReason === "writer_deleted"
										? m.crew_knowledge_reason_writer_deleted()
										: m.crew_knowledge_reason_writer_moved()}
								</div>
							{/if}
							{#if r.taint}
								<div class="meta flag">{m.crew_knowledge_tainted({ source: r.taint.source })}</div>
							{/if}
							{#if r.conflicts}
								<div class="meta flag" data-testid="knowledge-conflict">{m.crew_knowledge_conflict()}</div>
								{#each r.conflicts as c (c.id)}
									<p class="other">{c.text}</p>
								{/each}
							{/if}
							{#if r.supersededBy}
								<div class="meta">{m.crew_knowledge_superseded()}</div>
							{/if}
							<div class="meta">
								{m.crew_knowledge_confidence({ level: confidenceLabel(r.confidence) })}
								{#if r.expired}
									· {m.crew_knowledge_expired()}
								{:else if r.expires}
									· {m.crew_knowledge_expires({ date: dateOf(r.expires) })}
								{/if}
							</div>
							<div class="actions">
								{#if r.status === "pending"}
									<Button size="sm" disabled={k.busy} onclick={() => void k.decide(r.id, "approve")}>
										{m.crew_knowledge_approve()}
									</Button>
								{/if}
								{#if r.status === "retracted"}
									<Button size="sm" disabled={k.busy} onclick={() => void k.decide(r.id, "restore")}>
										{m.crew_knowledge_restore()}
									</Button>
								{:else}
									<Button
										size="sm"
										variant="ghost"
										disabled={k.busy}
										onclick={() => void k.decide(r.id, "retract")}
									>
										{m.crew_knowledge_retract()}
									</Button>
								{/if}
								<Button size="sm" variant="ghost" disabled={k.busy} onclick={() => startEdit(r)}>
									{m.common_action_edit()}
								</Button>
								<Button size="sm" variant="ghost" disabled={k.busy} onclick={() => void remove(r)}>
									{m.common_action_delete()}
								</Button>
							</div>
						{/if}
					</li>
				{:else}
					<li class="none">{empty}</li>
				{/each}
			</ul>

			<Row id="crew-knowledge-add-{hostKey}" label={m.crew_knowledge_add_title()} stack>
				<div class="add">
					<select class="input" bind:value={newScope} aria-label={m.crew_knowledge_add_scope()}>
						{#each data.scopes as s (s.scope)}
							<option value={s.scope}>{scopeLabel(s.scope, data.scopes)}</option>
						{/each}
					</select>
					<textarea
						class="text-field"
						bind:value={newText}
						placeholder={m.crew_knowledge_add_text()}
						aria-label={m.crew_knowledge_add_text()}></textarea>
					<div class="actions">
						<span class="meta">
							{m.crew_knowledge_bytes_left({ left: MAX_TEXT_BYTES - byteLength(newText) })}
						</span>
						<Button
							size="sm"
							disabled={k.busy || byteLength(newText) === 0 || byteLength(newText) > MAX_TEXT_BYTES}
							onclick={() => void add()}
						>
							{m.common_action_add()}
						</Button>
					</div>
				</div>
			</Row>

			<Row
				id="crew-knowledge-policy-{hostKey}"
				label={m.crew_knowledge_policy_label()}
				description={m.crew_knowledge_policy_hint()}
				stack
			>
				<div class="policy">
					{#each KINDS as kind (kind)}
						<label class="mode">
							<span>{kindLabel(kind)}</span>
							<select
								class="input"
								value={data.policy.write[kind]}
								aria-label={kindLabel(kind)}
								disabled={k.busy}
								onchange={(e) =>
									void k.setPolicy({
										write: { [kind]: (e.currentTarget as HTMLSelectElement).value as WriteMode } as Partial<
											Record<ScopeKind, WriteMode>
										>,
									})}
							>
								{#each MODES as mode (mode)}
									<option value={mode}>{modeLabel(mode)}</option>
								{/each}
							</select>
						</label>
					{/each}
					<label class="mode">
						<span>{m.crew_knowledge_ttl_label()}</span>
						<input
							class="input days"
							type="number"
							min="1"
							max="365"
							value={data.policy.ttl_days}
							aria-label={m.crew_knowledge_ttl_label()}
							onchange={(e) => {
								const days = Number((e.currentTarget as HTMLInputElement).value);
								if (days >= 1 && days <= 365) void k.setPolicy({ ttl_days: days });
							}}
						/>
					</label>
				</div>
			</Row>
		{:else if k.error}
			<p class="warn" role="alert">{k.error}</p>
		{/if}
	</Group>
{/if}

<style>
	.tabs {
		display: flex;
		gap: 4px;
		padding: 8px 12px 0;
		flex-wrap: wrap;
	}
	.tab {
		border: 0;
		background: transparent;
		color: var(--ca-text-secondary);
		font-size: 12px;
		padding: 4px 8px;
		border-radius: 6px;
		cursor: pointer;
	}
	.tab.on {
		background: var(--ca-surface-raised, transparent);
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	.records {
		list-style: none;
		margin: 0;
		padding: 8px 12px;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.record {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 8px 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
	}
	.record.stranger {
		border-color: var(--ca-semantic-warning, var(--ca-outline-subtle));
	}
	.scope {
		font-size: 11px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.text {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	.meta {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.other {
		margin: 0 0 0 8px;
		padding-left: 8px;
		border-left: 2px solid var(--ca-semantic-warning, var(--ca-text-secondary));
		font-size: 12px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.meta.flag,
	.warn {
		color: var(--ca-semantic-warning, var(--ca-text-secondary));
	}
	.warn {
		margin: 8px 12px;
		font-size: 12px;
	}
	.none {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.actions {
		display: flex;
		gap: 6px;
		align-items: center;
		flex-wrap: wrap;
	}
	.add,
	.policy {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: 100%;
	}
	.mode {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: 8px;
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.text-field {
		width: 100%;
		min-height: 64px;
		resize: vertical;
		font-size: 13px;
		padding: 8px;
		border-radius: 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base, transparent);
		color: var(--ca-text-primary);
	}
	.input {
		height: 28px;
		padding: 0 8px;
		border-radius: 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base, transparent);
		color: var(--ca-text-primary);
		font-size: 12px;
	}
	.days {
		width: 72px;
	}
</style>
