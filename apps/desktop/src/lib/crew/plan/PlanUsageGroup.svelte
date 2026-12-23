<!--
	Plan usage in a crew server's settings (#1267), under its engine accounts: each account's windows, "read now", and the
	owner's rule that holds automations above a share of the plan.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { Button, SegmentedControl, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import PlanWindows from "./PlanWindows.svelte";
	import { type PlanReply, loadPlan, planAccount, setPlanHold } from "./plan.ts";

	// `ownerOnly`: why the person reading may not change the hold rule (null: they may). Reading is everyone's.
	let { hostKey, ownerOnly = null }: { hostKey: string; ownerOnly?: string | null } = $props();

	let reply = $state<PlanReply | null>(null);
	let error = $state("");
	let busy = $state(false);

	async function load(refresh = false) {
		busy = refresh;
		try {
			reply = await loadPlan(hostKey, refresh);
			error = "";
		} catch (e) {
			error = errText(e);
		} finally {
			busy = false;
		}
	}
	// Read again when the server says a window moved.
	$effect(() => {
		void crew.planRevision;
		untrack(() => void load());
	});

	async function hold(value: string) {
		try {
			await setPlanHold(hostKey, Number(value));
		} catch (e) {
			toast.error(errText(e));
		}
		await load();
	}

	const holds = $derived(
		[0, 70, 80, 90, ...(reply?.holdPct && ![70, 80, 90].includes(reply.holdPct) ? [reply.holdPct] : [])].map(
			(p) => ({
				value: String(p),
				label: p === 0 ? m.crew_accounts_plan_hold_off() : m.crew_accounts_plan_hold_at({ pct: p }),
			}),
		),
	);
</script>

<Group title={m.crew_accounts_plan_title()} description={m.crew_accounts_plan_hint()}>
	{#if error}
		<Row id="crew-plan" label={m.crew_accounts_plan_title()} stack>
			<span class="bad" role="alert">{m.crew_accounts_plan_error({ reason: error })}</span>
		</Row>
	{:else if !reply}
		<Row id="crew-plan" label={m.crew_accounts_plan_title()} stack>
			<span class="note">{m.crew_accounts_plan_loading()}</span>
		</Row>
	{:else}
		{#each reply.readings as r (`${r.engine}/${r.account}/${r.crewmate ?? ""}`)}
			{@const who = r.crewmate
				? crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === r.crewmate)?.name
				: ""}
			<Row
				id={`crew-plan-${r.engine}-${r.account}-${r.crewmate ?? ""}`}
				label={who ? `${planAccount(r)} · ${who}` : planAccount(r)}
				stack
			>
				<PlanWindows reading={r} />
			</Row>
		{/each}
		<Row
			id="crew-plan-hold"
			label={m.crew_accounts_plan_hold()}
			description={ownerOnly
				? `${m.crew_accounts_plan_hold_hint()} ${ownerOnly}`
				: m.crew_accounts_plan_hold_hint()}
			stack
		>
			<SegmentedControl
				aria-label={m.crew_accounts_plan_hold()}
				size="sm"
				disabled={ownerOnly !== null}
				value={String(reply.holdPct ?? 0)}
				onchange={(v: string) => void hold(v)}
				items={holds}
			/>
		</Row>
		<Row id="crew-plan-refresh" label={m.crew_accounts_plan_refresh_label()}>
			<Button size="sm" variant="outlined" disabled={busy} onclick={() => void load(true)}>
				{busy ? m.crew_accounts_plan_loading() : m.crew_accounts_plan_refresh()}
			</Button>
		</Row>
	{/if}
</Group>

<style>
	.note {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.bad {
		font-size: 12px;
		color: var(--ca-semantic-error);
	}
</style>
