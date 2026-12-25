<!-- "Add a device → Computer": the same one-time code a phone uses, shown for a second computer of yours: the link to
     paste in its "Join with a code or link", or the code with the server ID. -->
<script lang="ts">
	import { Alert, Button, CopyButton, Spinner } from "@codeatlasdev/ui";
	import { clock, groupCode, pairUrl, secondsLeft, type PairStart } from "#lib/settings/mobile.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		pairing,
		now,
		busy,
		error,
		onstart,
	}: {
		pairing: { p: PairStart; at: number } | null;
		now: number;
		busy: boolean;
		/** Why a code could not be made. */
		error: string | null;
		onstart: () => void;
	} = $props();

	const left = $derived(pairing ? secondsLeft(pairing.p, pairing.at, now) : 0);
	const live = $derived(left > 0 ? pairing?.p : undefined);
</script>

<div class="computer">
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
		<p class="hint">{m.crew_access_computer_code_hint()}</p>
		<dl>
			<dt>{m.mobile_pair_card_one_time_code()}</dt>
			<dd class="code ca-selectable">{groupCode(live.code)}</dd>
			<dt>{m.crew_join_field_server()}</dt>
			<dd class="ca-selectable" data-testid="pair-server-id">{live.node_id}</dd>
		</dl>
		<p class="hint" role="timer">{m.mobile_pair_card_expires_in({ time: clock(left) })}</p>
	{:else if busy}
		<Spinner size={16} />
	{:else}
		{#if error}
			<Alert severity="error" title={m.mobile_pair_card_error_title()}>
				{m.mobile_pair_card_error_body({ error })}
			</Alert>
		{/if}
		<Button size="sm" variant="outlined" onclick={onstart}>{m.mobile_pair_card_new_code()}</Button>
	{/if}
</div>

<style>
	.computer {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 12px;
		font-size: 13px;
		line-height: 1.5;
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
