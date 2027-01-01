<!--
	A held call. Waiting, it names the act and shows the thing itself (the command, the diff, the plan, the address),
	docked above the box; with no actions it is read only. Once answered it is a receipt.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { escapeUnseen } from "#lib/crew/chat/taskView.ts";
	import { m } from "#lib/i18n/m.ts";
	import { kbd } from "#lib/keys.ts";
	import { actOf, allowedBy, beginning, besides, type Act } from "./act.ts";
	import Card from "./Card.svelte";
	import Lines from "./Lines.svelte";
	import MessageText from "./MessageText.svelte";
	import type { ApprovalItem } from "./model.ts";
	import Receipt from "./Receipt.svelte";
	import { risksOf, type Risk } from "./risk.ts";
	import { toolName } from "./tools.ts";
	import { answererName, duration } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	/** What the card waits on, as the engine asked it. */
	export interface Held {
		input?: unknown;
		title?: string | undefined;
		plan?: string | undefined;
		/** The plan above is only its beginning; the whole is in `plan_file`. */
		plan_partial?: boolean | undefined;
		plan_file?: string | undefined;
		rules?: string[] | undefined;
		/** The engine takes a message with a denial. */
		takes_reason?: boolean | undefined;
		/** The act in the place's own words, for a call that would otherwise only be "a command". */
		heading?: string | undefined;
		/** Why this person may not answer: the card is read only. */
		locked?: string | undefined;
		/** What the call holds has not all arrived: it cannot be allowed yet. */
		waiting?: boolean | undefined;
		/** What else the place knows about why it waits, one line each. */
		notes?: readonly string[] | undefined;
		/** What the second button grants, when it is not the session. */
		always_label?: string | undefined;
		/** Why the last answer did not arrive. */
		error?: string | undefined;
	}

	let {
		item,
		who,
		subject,
		held,
		cwd,
		place,
		engine = "",
		onallow,
		onalways,
		ondeny,
		onchanges,
		onopenfile,
		extra,
		trailing,
	}: {
		item: ApprovalItem;
		/** The name of who answered, when the place knows it. */
		who?: string | undefined;
		/** The command or file the held call is about, when an event said it. */
		subject?: string | undefined;
		held?: Held | undefined;
		cwd?: string | undefined;
		/** The folder and branch the act happens in. */
		place?: string | undefined;
		engine?: string | undefined;
		onallow?: (() => void) | undefined;
		ondeny?: (() => void) | undefined;
		/** Allows the rule on the card until the session ends. */
		onalways?: (() => void) | undefined;
		/** A plan sent back with words. */
		onchanges?: (() => void) | undefined;
		onopenfile?: ((path: string) => unknown) | undefined;
		/** The place's own controls, above the answers. */
		extra?: Snippet | undefined;
		/** The place's own control at the end of the answers' row. */
		trailing?: Snippet | undefined;
	} = $props();

	const clock = tickWhile(() => item.decision === undefined);
	const tool = $derived(toolName(item.tool));
	/** What the receipt says was answered: the command or file, else the tool's name. */
	const what = $derived(subject?.split("\n")[0] ?? tool);
	const source = $derived(
		item.source === "policy"
			? m.chat_by_policy()
			: item.source === "mode"
				? m.chat_by_mode()
				: item.source === "grant"
					? m.chat_by_grant()
					: (answererName(item.by) ?? m.chat_by_you()),
	);
	const act = $derived(
		actOf({
			tool: item.tool,
			// Never read from the subject: it is a summary, maybe cut, and an act is named only from the call itself.
			input: held?.input,
			title: held?.title ?? subject,
			plan: held?.plan,
			cwd,
		}),
	);

	function titleOf(a: Act): string {
		if (a.kind === "push") {
			const { remote, branch, force } = a;
			if (remote && branch)
				return (force ? m.chat_decision_force_branch : m.chat_decision_push_branch)({ remote, branch });
			if (remote) return (force ? m.chat_decision_force_remote : m.chat_decision_push_remote)({ remote });
			return force ? m.chat_decision_force() : m.chat_decision_push();
		}
		if (a.kind === "delete") {
			const [target = ""] = a.paths;
			if (a.paths.length > 1) return m.chat_decision_delete_many({ count: a.paths.length });
			return a.recursive ? m.chat_decision_delete_all({ target }) : m.chat_decision_delete({ target });
		}
		if (a.kind === "files") {
			const [first] = a.changes;
			if (a.changes.length > 1) return m.chat_decision_change_many({ count: a.changes.length });
			const file = first!.path;
			if (first!.op === "delete") return m.chat_decision_delete({ target: file });
			return first!.op === "write" ? m.chat_decision_write({ file }) : m.chat_decision_edit({ file });
		}
		if (a.kind === "web") return m.chat_decision_web({ host: a.host });
		if (a.kind === "read") return m.chat_decision_read({ file: a.path });
		if (a.kind === "plan") return m.chat_decision_plan();
		if (a.kind === "run") return m.chat_decision_run();
		return m.chat_approval_title({ tool });
	}

	function ruleText(rule: string): string {
		const a = allowedBy(rule);
		if (a.kind === "exact") return m.chat_decision_rule_exact({ command: a.command });
		if (a.kind === "prefix") return m.chat_decision_rule_prefix({ prefix: a.prefix });
		if (a.kind === "domain") return m.chat_decision_rule_domain({ host: a.host });
		if (a.kind === "match") return m.chat_decision_rule_match({ tool: a.tool, pattern: a.pattern });
		return m.chat_decision_rule_every({ tool: a.tool });
	}
	/** What the call holds, as it is shown: nothing in it may look like something else. */
	const seen = (text: string) => escapeUnseen(text, true);
	const rules = $derived(held?.rules ?? (item.rule ? [item.rule] : []));
	/** The lines of a diff drawn before the person asks for all of them. */
	const SHOWN = 400;
	/** The person asked for all of it, or opened the plan's file. */
	let opened = $state(false);
	const lines = $derived(act.kind === "files" ? act.changes.reduce((n, c) => n + c.lines.length, 0) : 0);
	const hidden = $derived(
		act.kind === "files" ? act.changes.reduce((n, c) => n + Math.max(0, c.lines.length - SHOWN), 0) : 0,
	);
	/** The one text of the card, when it has one. */
	const text = $derived(
		act.kind === "push" || act.kind === "delete" || act.kind === "run"
			? act.command
			: act.kind === "web"
				? act.url
				: act.kind === "read"
					? act.full
					: act.kind === "other"
						? act.detail
						: "",
	);
	/** What else the call asks for: an argument may change everything the command says. */
	const more = $derived(
		besides(act, held?.input)
			.map((line) => escapeUnseen(line))
			.join("\n"),
	);
	const RISKS: Record<Risk, () => string> = {
		force: m.chat_decision_force_risk,
		delete: m.chat_decision_risk_delete,
		discard: m.chat_decision_risk_discard,
		download: m.chat_decision_risk_download,
		admin: m.chat_decision_risk_admin,
		push: m.chat_decision_risk_push,
	};
	/** What the title does not say already. */
	const risks = $derived(
		act.kind === "run" ? risksOf(act.command) : act.kind === "push" && act.force ? (["force"] as const) : [],
	);
	const cut = (whole: string) => beginning(whole).length < whole.length;
	const clipped = $derived(cut(text) || cut(more));
	const partial = $derived(act.kind === "plan" && held?.plan_partial === true);
	const rest = $derived(!opened && (hidden > 0 || clipped || partial));
	const allowText = $derived(
		!rest
			? act.kind === "plan"
				? m.chat_decision_approve()
				: m.chat_allow()
			: partial
				? m.chat_decision_approve_unseen_plan()
				: hidden
					? m.chat_decision_allow_unseen_lines({ count: hidden })
					: m.chat_decision_allow_unseen_rest(),
	);
	/** Whether part of what would be allowed has not been shown. */
	export const unseen = () => rest || held?.waiting === true;
	const heading = $derived((act.kind === "run" || act.kind === "other") && held?.heading);
	const shown = (whole: string) => (opened || !cut(whole) ? whole : `${beginning(whole)}…`);
	const shownText = $derived(seen(shown(text)));
	/** A no of the person at this computer is said to them as theirs. */
	const mine = $derived(
		item.decision === "deny" &&
			who === undefined &&
			(item.source === undefined || item.source === "person") &&
			(item.by === undefined || item.by === "desktop"),
	);
</script>

{#if item.decision === undefined}
	<Card title={escapeUnseen(heading || titleOf(act))}>
		{#if place}<div class="place">{place}</div>{/if}
		<div class="thing">
			{#if act.kind === "push" || act.kind === "delete" || act.kind === "run"}
				<pre class="ca-selectable">{shownText}</pre>
				{#each risks as risk (risk)}<p class="risk">{RISKS[risk]()}</p>{/each}
			{:else if act.kind === "files"}
				{#each act.changes as change (change.full)}
					{#if act.changes.length > 1}<div class="path" title={seen(change.full)}>
							{seen(change.path)}
						</div>{/if}
					{#if change.every}<p>{m.chat_decision_every()}</p>{/if}
					{#if change.lines.length}
						<Lines wrap lines={(opened ? change.lines : change.lines.slice(0, SHOWN)).map(seen)} />
					{:else}
						<pre class="ca-selectable" title={seen(change.full)}>{seen(change.path)}</pre>
					{/if}
				{/each}
			{:else if act.kind === "web" || act.kind === "read"}
				<pre class="ca-selectable">{shownText}</pre>
			{:else if act.kind === "plan"}
				<MessageText text={act.text} />
			{:else if act.detail}
				<pre class="ca-selectable">{shownText}</pre>
			{/if}
			{#if more}<pre class="ca-selectable more">{shown(more)}</pre>{/if}
		</div>
		{#if partial}
			<p class="risk">{m.chat_decision_plan_partial()}</p>
			{#if held?.plan_file && onopenfile}
				<div>
					<Button
						size="sm"
						variant="outlined"
						tone="neutral"
						onclick={() => {
							opened = true;
							onopenfile(held!.plan_file!);
						}}>{m.chat_decision_open_plan()}</Button
					>
				</div>
			{/if}
		{:else if rest}
			<div>
				<Button size="sm" variant="outlined" tone="neutral" onclick={() => (opened = true)}
					>{hidden ? m.chat_decision_show_lines({ count: lines }) : m.chat_decision_show_rest()}</Button
				>
			</div>
		{/if}
		{#each held?.notes ?? [] as note, i (i)}
			<p>{note}</p>
		{/each}
		{#if held?.locked}<p role="note">{held.locked}</p>{/if}
		{#if held?.error}<p class="risk" role="alert">{held.error}</p>{/if}
		{@render extra?.()}
		{#if onallow || ondeny}
			<div class="actions">
				<Button size="sm" variant={rest ? "outlined" : "filled"} disabled={held?.waiting} onclick={onallow}
					>{allowText}{#if !rest}<kbd>1</kbd>{/if}</Button
				>
				{#if onalways && (rules.length || held?.always_label) && act.kind !== "plan"}
					<Button
						size="sm"
						variant="outlined"
						tone="neutral"
						disabled={rest || held?.waiting}
						onclick={onalways}>{held?.always_label ?? m.chat_allow_session()}<kbd>2</kbd></Button
					>
				{/if}
				{#if act.kind === "plan" && onchanges}
					<Button size="sm" variant="outlined" tone="neutral" onclick={onchanges}
						>{m.chat_decision_changes()}<kbd>3</kbd></Button
					>
				{:else}
					<Button size="sm" variant="outlined" tone="neutral" onclick={ondeny}
						>{m.chat_deny()}<kbd>3</kbd></Button
					>
				{/if}
				{#if !rest}<span class="quick">{m.chat_decision_allow_key({ key: kbd("cmd-enter") })}</span>{/if}
				{@render trailing?.()}
			</div>
			{#if onalways && rules.length && act.kind !== "plan"}
				<p title={seen(rules.join(", "))}>{seen(rules.map(ruleText).join(" · "))}</p>
			{/if}
			<p>
				{!held?.takes_reason
					? m.chat_decision_reason_follows({ engine })
					: act.kind === "plan"
						? m.chat_decision_reason_plan({ key: kbd("enter") })
						: m.chat_decision_reason({ key: kbd("enter") })}
			</p>
		{/if}
		{#if item.expiresAt > clock.now}
			<p>{m.chat_expires_in({ time: duration(item.expiresAt - clock.now) })}</p>
		{/if}
	</Card>
{:else if item.decision === "timeout"}
	<Receipt tone="late" text={m.chat_receipt_expired({ tool: what })} at={item.resolvedAt} />
{:else if item.decision === "cut"}
	<Receipt tone="late" text={m.chat_receipt_cut({ tool: what })} at={item.resolvedAt} />
{:else if item.decision === "closed"}
	<Receipt tone="late" text={m.chat_receipt_closed({ tool: what })} at={item.resolvedAt} />
{:else}
	{@const said =
		item.decision === "allow"
			? m.chat_receipt_allowed({ tool: what })
			: mine
				? m.chat_decision_receipt_you({ tool: what })
				: m.chat_receipt_denied({ tool: what })}
	<Receipt
		tone={item.decision === "allow" ? "yes" : "no"}
		text={item.reason ? m.chat_decision_receipt_why({ text: said, reason: item.reason }) : said}
		who={mine ? undefined : (who ?? source)}
		at={item.resolvedAt}
	/>
{/if}

<style>
	.place {
		margin-top: -6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.thing {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
		max-height: min(32vh, 300px);
		overflow: auto;
	}
	pre {
		flex: none;
		margin: 0;
		padding: 8px 10px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		font-family: var(--mono);
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.more {
		background: none;
		padding-block: 0;
		color: var(--ca-text-secondary);
	}
	.path {
		font-family: var(--mono);
		font-size: 12px;
		overflow-wrap: anywhere;
	}
	.risk {
		color: var(--ca-text-primary);
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	kbd {
		margin-left: 6px;
		font-family: var(--mono);
		font-size: 11px;
		opacity: 0.7;
	}
	.quick {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
</style>
