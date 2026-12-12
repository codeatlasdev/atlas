<!-- Audit: everything the crewmate did and was asked, append-only on the crew server: tool calls with their input,
     approvals and who answered, tasks, setting changes. Filter by group; Copy puts the whole entry (nothing shortened,
     secrets already replaced by hostd) on the clipboard. -->
<script lang="ts">
	import { toast } from "@codeatlasdev/ui";
	import { Copy, RefreshCw, ShieldAlert, ShieldCheck } from "@lucide/svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import {
		AUDIT_GROUPS,
		auditCopyText,
		auditGroupLabel,
		auditKindLabel,
		auditSummary,
		filterAudit,
		type AuditGroup,
	} from "#lib/crew/settings/audit.ts";
	import { crew as crewStore } from "#lib/stores/crew.svelte.ts";
	import {
		type ChainChange,
		chainSummary,
		changeStatusLabel,
		loadAccepted,
		loadBehind,
		loadNotices,
	} from "#lib/crew/settings/auditChain.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, settings }: { crewmate: Crewmate; settings: CrewmateSettings } = $props();

	let group = $state<AuditGroup | null>(null);
	const shown = $derived(filterAudit(settings.auditEntries, group));
	const server = $derived(crewStore.servers.find((h) => h.key === crewStore.selected?.hostKey));
	// A pinned line the server no longer holds: the history was cut or rewritten since this computer saw it.
	const changes = $derived(server?.auditChanges ?? []);
	const mine = $derived(settings.chain?.logs[0]);
	// A log the last sync could not catch up on: said here until it does, nothing to accept.
	const behind = $derived.by(() => {
		void changes;
		return server ? loadBehind(server.key) : [];
	});
	// A pin dropped because the crewmate was deleted: said here for a week, nothing to accept.
	const notices = $derived.by(() => {
		void changes;
		return server ? loadNotices(server.key, Math.floor(Date.now() / 1000)) : [];
	});
	// Accepting is two steps: the person sees what they are accepting, then confirms.
	let confirming = $state(false);
	// What the dialog shows is what is accepted: a change that arrives while it is open waits for the next look.
	let snapshot = $state<ChainChange[]>([]);
	let acceptError = $state("");
	const accepted = $derived(server && changes.length === 0 ? loadAccepted(server.key).slice(0, 3) : []);
	const short = (h: string) => h.slice(0, 12);

	async function accept() {
		if (!server) return;
		acceptError = "";
		try {
			await crewStore.acceptAuditHistory(server.key, snapshot);
			confirming = false;
		} catch (e) {
			acceptError = String(e);
		}
	}

	// Loaded when the section opens, not with the dialog: a long log is not worth reading until someone asks.
	$effect(() => {
		void settings.loadAudit();
	});

	const when = (ts: number) => dateTime(ts * 1000, { dateStyle: "short", timeStyle: "medium" });

	function copy(text: string) {
		navigator.clipboard.writeText(text).then(
			() => toast.success(m.crew_settings_audit_section_copied()),
			() => toast.error(m.crew_settings_audit_section_could_not_copy()),
		);
	}
</script>

<section class="card audit-card">
	<div class="card-head">
		<span class="row-label">{m.crew_settings_audit_section_what_name_did({ name: crewmate.name })}</span>
		<span class="head-actions">
			<select
				class="field-select compact"
				bind:value={group}
				aria-label={m.crew_settings_audit_section_filter_by_kind()}
			>
				<option value={null}>{m.crew_settings_audit_section_everything()}</option>
				{#each AUDIT_GROUPS as g (g)}
					<option value={g}>{auditGroupLabel(g)}</option>
				{/each}
			</select>
			<button
				class="icon-btn"
				aria-label={m.crew_settings_audit_section_refresh()}
				title={m.crew_settings_audit_section_refresh()}
				onclick={() => void settings.loadAudit()}
			>
				<RefreshCw size={14} />
			</button>
			<button
				class="icon-btn"
				aria-label={m.crew_settings_audit_section_copy_everything_shown()}
				title={m.crew_settings_audit_section_copy_everything_shown()}
				disabled={!shown.length}
				onclick={() => copy(shown.map(auditCopyText).join("\n\n"))}
			>
				<Copy size={14} />
			</button>
		</span>
	</div>
	<p class="row-hint">
		{m.crew_settings_audit_section_written_by_the_crew_server({ name: crewmate.name })}
	</p>

	{#each behind as b (b.log)}
		<div class="chain chain-bad" role="alert">
			<ShieldAlert size={14} />
			<span>{m.crew_settings_audit_chain_behind({ log: b.log, gap: b.gap })}</span>
		</div>
	{/each}
	{#each notices as n (n.log + n.at)}
		<div class="chain" class:chain-bad={n.unproven} role={n.unproven ? "alert" : "status"}>
			{#if n.unproven}<ShieldAlert size={14} />{:else}<ShieldCheck size={14} />{/if}
			<span>
				{n.unproven
					? m.crew_settings_audit_chain_notice_deleted_unproven({ id: n.log.replace("crewmate:", "") })
					: m.crew_settings_audit_chain_notice_deleted({ id: n.log.replace("crewmate:", "") })}
			</span>
		</div>
	{/each}
	{#if changes.length}
		<div class="chain chain-bad" role="alert">
			<ShieldAlert size={14} />
			<span>
				{m.crew_settings_audit_chain_changed_chip({ since: when(Math.min(...changes.map((c) => c.since))) })}
			</span>
			<button
				class="btn"
				onclick={() => {
					if (!confirming) snapshot = [...changes];
					confirming = !confirming;
				}}
			>
				{m.crew_settings_audit_chain_accept()}
			</button>
		</div>
		{#if confirming}
			<div class="chain chain-bad" role="alertdialog" aria-label={m.crew_settings_audit_chain_accept_title()}>
				<strong>{m.crew_settings_audit_chain_accept_title()}</strong>
				<ul class="accept-rows">
					{#each snapshot as c (c.log + c.seq + (c.line?.seq ?? ""))}
						<li>
							{#if c.head && c.status !== "contradicted"}
								{m.crew_settings_audit_chain_accept_row({
									log: c.log,
									seq: c.seq,
									hash: short(c.hash),
									head: c.head.seq,
									headHash: short(c.head.hash),
								})}
							{:else}
								{c.log}
							{/if}
							<span class="row-hint">{changeStatusLabel(c.status)}</span>
						</li>
					{/each}
				</ul>
				<p class="row-hint">{m.crew_settings_audit_chain_accept_hint()}</p>
				{#if acceptError}<p class="row-hint">{acceptError}</p>{/if}
				<span class="head-actions">
					<button class="btn" onclick={() => void accept()}>
						{m.crew_settings_audit_chain_accept_confirm()}
					</button>
					<button class="btn" onclick={() => (confirming = false)}>{m.common_action_cancel()}</button>
				</span>
			</div>
		{/if}
	{:else if accepted.length}
		{#each accepted as a (a.log + a.at)}
			<p class="row-hint">
				{m.crew_settings_audit_chain_accepted_before({ log: a.log, seq: a.seq, when: when(a.at) })}
			</p>
		{/each}
	{/if}
	{#if server?.auditChainCap}
		<div class="chain" class:chain-bad={mine?.status === "broken"}>
			{#if mine?.status === "broken"}<ShieldAlert size={14} />{:else}<ShieldCheck size={14} />{/if}
			<span>{mine ? chainSummary(mine) : settings.chainError}</span>
			<button class="btn" disabled={settings.chainBusy} onclick={() => void settings.verifyChain()}>
				{settings.chainBusy ? m.crew_settings_audit_chain_verifying() : m.crew_settings_audit_chain_verify()}
			</button>
		</div>
		{#if settings.chain?.keysExposed}
			<p class="row-hint">{m.crew_settings_audit_chain_exposed()}</p>
		{/if}
	{:else if server}
		<p class="row-hint">{m.crew_settings_audit_chain_unsupported()}</p>
	{/if}

	{#if settings.auditLoading && !settings.auditEntries.length}
		<div class="empty">{m.common_state_loading()}</div>
	{:else if settings.auditError}
		<div class="empty">
			{m.crew_settings_audit_section_could_not_read_the_audit({ auditError: settings.auditError })}
		</div>
	{:else if !shown.length}
		<div class="empty">
			{settings.auditEntries.length
				? m.crew_settings_audit_section_nothing_of_this_kind()
				: m.crew_settings_audit_section_nothing_recorded_yet()}
		</div>
	{:else}
		<ul class="entries" role="list">
			{#each shown as e (e.seq)}
				<li class="entry">
					<span class="when">{when(e.ts)}</span>
					<span class="kind kind-{e.kind}">{auditKindLabel(e.kind)}</span>
					<span class="summary" title={auditSummary(e)}>{auditSummary(e)}</span>
					<button
						class="icon-btn"
						aria-label={m.crew_settings_audit_section_copy_this_entry()}
						title={m.crew_settings_audit_section_copy_this_entry()}
						onclick={() => copy(auditCopyText(e))}
					>
						<Copy size={13} />
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</section>

<style>
	.chain {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 6px 0;
		font-size: 12px;
	}
	.chain-bad {
		color: var(--danger, #d33);
		font-weight: 600;
	}
	.chain[role="alertdialog"] {
		flex-direction: column;
		align-items: flex-start;
		font-weight: 400;
	}
	.accept-rows {
		margin: 0;
		padding-left: 16px;
		overflow-wrap: anywhere;
	}
	.audit-card {
		flex: 1;
		min-height: 280px;
		min-width: 0;
	}
	.btn {
		font: inherit;
		font-size: 12px;
		padding: 4px 10px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
		cursor: default;
	}
	.btn:hover:not(:disabled) {
		border-color: var(--ca-action-focus, var(--ca-brand-main));
	}
	.btn:disabled {
		opacity: 0.5;
	}
	.btn:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: 1px;
	}
	.head-actions {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	.icon-btn {
		display: inline-grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.icon-btn:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.icon-btn:disabled {
		opacity: 0.4;
	}
	.icon-btn:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: -2px;
	}
	.entries {
		list-style: none;
		margin: 0;
		padding: 0;
		overflow-y: auto;
		min-height: 0;
	}
	.entry {
		display: grid;
		grid-template-columns: 9.5em 8.5em minmax(0, 1fr) auto;
		align-items: center;
		gap: 10px;
		padding: 6px 0;
		font-size: 12px;
	}
	.entry + .entry {
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	.when {
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.kind {
		color: var(--ca-text-secondary);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.kind-approval_decision,
	.kind-approval_asked {
		color: var(--ca-brand-main);
	}
	.kind-secret_set,
	.kind-secret_read,
	.kind-secret_denied,
	.kind-secret_revoked,
	.kind-secret_restored,
	.kind-secret_mode_changed,
	.kind-memory_changed,
	.kind-profile_changed,
	.kind-config_changed {
		color: var(--ca-semantic-warning, var(--ca-text-primary));
	}
	.summary {
		min-width: 0;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: var(--ca-font-mono, ui-monospace, monospace);
	}
	.empty {
		color: var(--ca-text-secondary);
		font-size: 13px;
		padding: 12px 0;
	}
</style>
