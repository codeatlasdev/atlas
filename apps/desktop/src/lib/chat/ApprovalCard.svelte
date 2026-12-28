<!--
	A held call. The place gives what is for (`detail`) and its own actions; without them the card offers Allow and Deny.
	Once answered it is a receipt.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import Card from "./Card.svelte";
	import type { ApprovalItem } from "./model.ts";
	import Receipt from "./Receipt.svelte";
	import { toolName } from "./tools.ts";
	import { answererName, duration } from "./words.ts";
	import { tickWhile } from "./tick.svelte.ts";

	let {
		item,
		who,
		subject,
		detail,
		actions,
		onallow,
		onalways,
		ondeny,
	}: {
		item: ApprovalItem;
		/** The name of who answered, when the place knows it. */
		who?: string | undefined;
		/** The command or file the held call is about, when an event said it. */
		subject?: string | undefined;
		detail?: Snippet | undefined;
		actions?: Snippet | undefined;
		onallow?: (() => void) | undefined;
		ondeny?: (() => void) | undefined;
		/** Allows the rule on the card until the session ends. */
		onalways?: (() => void) | undefined;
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
</script>

{#if item.decision === undefined}
	<Card title={m.chat_approval_title({ tool })}>
		{#if detail}
			{@render detail()}
		{:else if subject}
			<pre class="ca-selectable">{subject}</pre>
		{/if}
		{#if actions}
			{@render actions()}
		{:else if onallow || ondeny}
			<div class="actions">
				<Button size="sm" onclick={onallow}>{m.chat_allow()}</Button>
				<Button size="sm" variant="outlined" tone="neutral" onclick={ondeny}>{m.chat_deny()}</Button>
			</div>
			{#if item.rule && onalways}
				<div class="always">
					<Button size="sm" variant="ghost" tone="neutral" onclick={onalways}>{m.chat_allow_session()}</Button
					>
					<code class="ca-selectable">{item.rule}</code>
				</div>
			{/if}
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
	<Receipt
		tone={item.decision === "allow" ? "yes" : "no"}
		text={item.decision === "allow"
			? m.chat_receipt_allowed({ tool: what })
			: m.chat_receipt_denied({ tool: what })}
		who={who ?? source}
		at={item.resolvedAt}
	/>
{/if}

<style>
	pre {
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
	.always {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
		min-width: 0;
	}
	code {
		font-family: var(--mono);
		font-size: 12px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
