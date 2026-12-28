<!--
  The audit of a crew server on its settings page: the newest 200 lines of the crew-wide log (everything crewmates did
  and were asked, who answered, which settings changed), written by the server and append-only. Filter by kind, copy one
  entry, and verify the hash chain of every log of the server. A crewmate's own log is in its settings, under Audit.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Select, Spinner, toast } from "@codeatlasdev/ui";
	import { Copy, RefreshCw, ShieldAlert, ShieldCheck } from "@lucide/svelte";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { errText } from "#lib/api.ts";
	import {
		AUDIT_GROUPS,
		auditCopyText,
		auditGroupLabel,
		auditKindLabel,
		auditSummary,
		filterAudit,
		parseAudit,
		type AuditEntry,
		type AuditGroup,
	} from "#lib/crew/settings/audit.ts";
	import { parseVerify, type VerifyReply } from "#lib/crew/settings/auditChain.ts";
	import { hostCall } from "#lib/host.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey }: { hostKey: string } = $props();

	const server = $derived(crew.servers.find((h) => h.key === hostKey));
	let entries = $state<AuditEntry[]>([]);
	let loading = $state(true);
	let error = $state("");
	let group = $state<string>("all");
	let chain = $state<VerifyReply | null>(null);
	let chainBusy = $state(false);
	let chainError = $state("");

	const shown = $derived(filterAudit(entries, group === "all" ? null : (group as AuditGroup)));
	const broken = $derived(chain?.logs.filter((l) => l.status === "broken") ?? []);
	const partial = $derived(chain?.logs.filter((l) => l.status === "partial") ?? []);
	const crewmateName = (e: AuditEntry) =>
		e.crewmate_id ? server?.crewmates.find((c) => c.id === e.crewmate_id)?.name : undefined;
	const when = (ts: number) => dateTime(ts * 1000, { dateStyle: "short", timeStyle: "medium" });

	async function load() {
		loading = true;
		error = "";
		try {
			entries = parseAudit(await hostCall("crew_audit", { host: hostKey, limit: 200 }));
		} catch (e) {
			error = errText(e);
		} finally {
			loading = false;
		}
	}

	async function verify() {
		chainBusy = true;
		chainError = "";
		try {
			chain = parseVerify(await hostCall("crew_audit_verify", { host: hostKey }));
		} catch (e) {
			chain = null;
			chainError = errText(e);
		} finally {
			chainBusy = false;
		}
	}

	function copy(text: string) {
		navigator.clipboard.writeText(text).then(
			() => marked("copied").success(m.crew_settings_audit_section_copied()),
			() => toast.error(m.crew_settings_audit_section_could_not_copy()),
		);
	}

	onMount(() => void load());
</script>

<Group title={m.settings_registry_crew_server_group_audit()}>
	<Row
		id="crew-audit"
		label={m.settings_registry_crew_server_audit_label()}
		description={m.settings_registry_crew_server_audit_description()}
		stack
	>
		<div class="bar">
			<div class="kind">
				<Select
					size="sm"
					width="full"
					label={m.crew_settings_audit_section_filter_by_kind()}
					hideLabel
					bind:value={group}
					options={[
						{ value: "all", label: m.crew_settings_audit_section_everything() },
						...AUDIT_GROUPS.map((g) => ({ value: g, label: auditGroupLabel(g) })),
					]}
				/>
			</div>
			<Button size="sm" variant="ghost" disabled={loading} onclick={() => void load()}>
				{#snippet leading()}<RefreshCw size={13} />{/snippet}
				{m.crew_settings_audit_section_refresh()}
			</Button>
			<Button
				size="sm"
				variant="ghost"
				disabled={!shown.length}
				onclick={() => copy(shown.map(auditCopyText).join("\n\n"))}
			>
				{#snippet leading()}<Copy size={13} />{/snippet}
				{m.crew_settings_audit_section_copy_everything_shown()}
			</Button>
			{#if server?.auditChainCap}
				<Button size="sm" variant="outlined" disabled={chainBusy} onclick={() => void verify()}>
					{chainBusy ? m.crew_settings_audit_chain_verifying() : m.crew_settings_audit_chain_verify()}
				</Button>
			{/if}
		</div>
		{#snippet below()}
			{#if server && !server.auditChainCap}
				<p class="note">{m.crew_settings_audit_chain_unsupported()}</p>
			{/if}
			{#if chainError}
				<p class="chain bad" role="alert"><ShieldAlert size={14} />{chainError}</p>
			{:else if chain}
				<p class="chain" class:bad={broken.length > 0} role="status">
					{#if broken.length > 0}<ShieldAlert size={14} />{:else}<ShieldCheck size={14} />{/if}
					{broken.length > 0
						? m.crew_server_page_audit_broken({ count: broken.length, log: broken[0]?.log ?? "" })
						: partial.length > 0
							? m.crew_server_page_audit_partial({ count: chain.logs.length, unchained: partial.length })
							: m.crew_server_page_audit_ok({ count: chain.logs.length })}
				</p>
			{/if}
			{#if loading && entries.length === 0}
				<p class="note"><Spinner size={12} /> {m.common_state_loading()}</p>
			{:else}
				{#if error}
					<p class="note bad" role="alert">
						{m.crew_settings_audit_section_could_not_read_the_audit({ auditError: error })}
					</p>
				{/if}
				{#if shown.length}
					<ul class="entries">
						{#each shown as e (e.seq)}
							<li class="entry">
								<span class="when">{when(e.ts)}</span>
								<span class="what">{auditKindLabel(e.kind)}</span>
								<span class="summary" title={auditSummary(e)}>
									{#if crewmateName(e)}<b>{crewmateName(e)}</b>{" "}{/if}{auditSummary(e)}
								</span>
								<Button
									size="sm"
									variant="ghost"
									aria-label={m.crew_settings_audit_section_copy_this_entry()}
									title={m.crew_settings_audit_section_copy_this_entry()}
									onclick={() => copy(auditCopyText(e))}
								>
									<Copy size={13} />
								</Button>
							</li>
						{/each}
					</ul>
				{:else if !error}
					<p class="note">
						{entries.length
							? m.crew_settings_audit_section_nothing_of_this_kind()
							: m.crew_settings_audit_section_nothing_recorded_yet()}
					</p>
				{/if}
			{/if}
		{/snippet}
	</Row>
</Group>

<style>
	.bar {
		width: 100%;
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
	}
	/* On its own line, as wide as the fields above it: stacked fields keep one edge. */
	.kind {
		flex: 1 0 100%;
	}
	.note,
	.chain {
		margin: 0 0 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		display: flex;
		align-items: center;
		gap: 6px;
	}
	.bad {
		color: var(--ca-semantic-error);
		font-weight: 600;
	}
	.entries {
		list-style: none;
		margin: 0;
		padding: 0;
		max-height: 360px;
		overflow-y: auto;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	.entry {
		display: grid;
		grid-template-columns: 9.5rem 9rem minmax(0, 1fr) auto;
		gap: 8px;
		align-items: center;
		padding: 6px 0;
		font-size: 12px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.when {
		color: var(--ca-text-secondary);
		font-variant-numeric: tabular-nums;
	}
	.what {
		font-weight: 600;
	}
	.summary {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
