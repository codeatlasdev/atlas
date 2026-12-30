<!-- "Add a device → Computer": the code a second computer of yours takes in "Join with a code or link". The short code
     first, with the long link one step behind; from a server that gives no short code, the link and the six digits. -->
<script lang="ts">
	import { Alert, Button, CopyButton, Spinner } from "@codeatlasdev/ui";
	import { clock, groupCode, pairUrl, secondsLeft, type PairStart } from "#lib/settings/mobile.ts";
	import CodeEnded from "#lib/components/pairing/CodeEnded.svelte";
	import ShortCode from "#lib/components/pairing/ShortCode.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		pairing,
		now,
		busy,
		error,
		onstart,
		ended = false,
	}: {
		pairing: { p: PairStart; at: number } | null;
		now: number;
		busy: boolean;
		/** Why a code could not be made. */
		error: string | null;
		onstart: () => void;
		/** Too many wrong tries ended the code. */
		ended?: boolean;
	} = $props();

	const left = $derived(pairing ? secondsLeft(pairing.p, pairing.at, now) : 0);
	const live = $derived(left > 0 ? pairing?.p : undefined);
	const short = $derived(pairing?.p.short_code);
</script>

{#snippet long()}
	<p>{m.crew_access_computer_paste()}</p>
	{#if live}
		<div class="value">
			<code class="ca-selectable" data-testid="pair-link">{pairUrl(live)}</code>
			<CopyButton
				size="sm"
				variant="ghost"
				label={m.mobile_pair_card_copy_link()}
				value={pairUrl(live)}
				toast={m.mobile_pair_card_link_copied()}
			/>
		</div>
		{#if !short}
			<p class="hint">{m.crew_access_computer_code_hint()}</p>
			<dl>
				<dt>{m.mobile_pair_card_one_time_code()}</dt>
				<dd class="code ca-selectable">{groupCode(live.code)}</dd>
				<dt>{m.crew_join_field_server()}</dt>
				<dd class="ca-selectable" data-testid="pair-server-id">{live.node_id}</dd>
			</dl>
		{/if}
		<p class="hint" role="timer">{m.mobile_pair_card_expires_in({ time: clock(left) })}</p>
	{:else if busy}
		<Spinner size={16} />
	{:else}
		<Button size="sm" variant="outlined" onclick={onstart}>{m.mobile_pair_card_new_code()}</Button>
	{/if}
{/snippet}

<div class="computer">
	{#if error && !live && !busy}
		<Alert severity="error" title={m.mobile_pair_card_error_title()}>
			{m.mobile_pair_card_error_body({ error })}
		</Alert>
	{/if}
	{#if ended}
		<CodeEnded onrenew={onstart} {busy} />
	{:else if short && pairing}
		<ShortCode
			code={short}
			expiresAt={pairing.at + (pairing.p.short_expires_in_s ?? 0) * 1000}
			hint={m.pairing_hint_server()}
			onrenew={onstart}
			{busy}
		/>
		<details>
			<summary>{m.pairing_long_link()}</summary>
			<div class="inner">{@render long()}</div>
		</details>
	{:else}
		{@render long()}
	{/if}
</div>

<style>
	details {
		width: 100%;
	}
	summary {
		cursor: pointer;
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.computer,
	.inner {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 12px;
		font-size: 13px;
		line-height: 1.5;
	}
	.inner {
		margin-top: 10px;
	}
	p,
	dl,
	dd {
		margin: 0;
	}
	.value {
		display: flex;
		align-items: flex-start;
		gap: 8px;
		width: 100%;
		box-sizing: border-box;
		padding: 8px 10px;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
	}
	code {
		flex: 1;
		min-width: 0;
		font-size: 12px;
		overflow-wrap: anywhere;
	}
	dl {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 6px 16px;
		width: 100%;
	}
	dt {
		color: var(--ca-text-secondary);
	}
	dd {
		min-width: 0;
		overflow-wrap: anywhere;
		font-family: var(--ca-font-mono, monospace);
	}
	.code {
		font-size: 20px;
		font-weight: 600;
		letter-spacing: 0.08em;
	}
	.hint {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
</style>
