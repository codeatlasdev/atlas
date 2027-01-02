<!-- A short code to read aloud or copy: the code itself is the button, with the time it has left beside it and, when it
     ends, one button for a new one. -->
<script lang="ts">
	import { said } from "#lib/shell/said.ts";
	import { Check, Copy } from "@lucide/svelte";
	import { Button, toast } from "@codeatlasdev/ui";
	import { useNow } from "#lib/clock.svelte.ts";
	import { clock } from "#lib/settings/mobile.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		code,
		expiresAt,
		ttlMs = 600_000,
		hint,
		onrenew,
		renewNote,
		busy = false,
	}: {
		/** As the host shows it: `K7QF2-M9XTP`. */
		code: string;
		/** Unix ms. */
		expiresAt: number;
		/** The whole life of a code, for the bar that drains. */
		ttlMs?: number;
		/** Where the other person types it. */
		hint?: string;
		/** A new code. Without it an ended code only says so. */
		onrenew?: () => void;
		/** What a new code costs, said beside the button. */
		renewNote?: string;
		busy?: boolean;
	} = $props();

	const tick = useNow(1000);
	// The shared clock ticks once a second, so `now` can be older than the code: never above the whole life.
	const left = $derived(Math.min(ttlMs, Math.max(0, expiresAt - tick.now)));
	const live = $derived(left > 0);
	const groups = $derived(code.split("-"));
	let copied = $state(false);

	async function copy() {
		try {
			await navigator.clipboard.writeText(code);
			copied = true;
			said(m.crew_invite_code_copied());
		} catch (e) {
			toast.error(String(e));
		}
	}
	$effect(() => {
		void code;
		copied = false;
	});
</script>

<div class="short" class:ended={!live} data-testid="short-code">
	<button
		type="button"
		class="code"
		disabled={!live}
		aria-label={m.pairing_code_aria({ code: [...code.replace("-", "")].join(" ") })}
		onclick={copy}
	>
		{#each groups as group, i (i)}
			<span class="group">{group}</span>
		{/each}
	</button>
	{#if live}
		<div class="bar" aria-hidden="true"><i style:width="{(left / ttlMs) * 100}%"></i></div>
		<div class="line">
			<Button size="sm" onclick={copy}>
				{#snippet leading()}{#if copied}<Check size={13} />{:else}<Copy size={13} />{/if}{/snippet}
				{copied ? m.computers_share_copied() : m.crew_invite_copy_code()}
			</Button>
			<span class="timer" role="timer">{m.computers_share_left({ time: clock(Math.ceil(left / 1000)) })}</span
			>
		</div>
		{#if hint}<p class="hint">{hint}</p>{/if}
	{:else}
		<div class="line">
			{#if onrenew}
				<Button size="sm" onclick={onrenew} loading={busy}>{m.mobile_pair_card_new_code()}</Button>
			{/if}
			<span class="gone" role="status">{m.computers_share_expired()}</span>
		</div>
		{#if onrenew && renewNote}<p class="hint">{renewNote}</p>{/if}
	{/if}
</div>

<style>
	.short {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 10px;
		width: 100%;
		min-width: 0;
	}
	.code {
		display: flex;
		gap: 0.6em;
		max-width: 100%;
		padding: 0;
		border: 0;
		background: none;
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: clamp(28px, 6vw, 40px);
		line-height: 1.15;
		font-weight: 650;
		letter-spacing: 0.08em;
		color: var(--ca-text-primary);
		cursor: copy;
	}
	.code:disabled {
		cursor: default;
	}
	.ended .code {
		color: var(--ca-text-secondary);
		text-decoration: line-through;
		text-decoration-thickness: 2px;
		opacity: 0.6;
	}
	.bar {
		width: 100%;
		max-width: 340px;
		height: 3px;
		border-radius: 2px;
		background: var(--ca-surface-sunken);
		overflow: hidden;
	}
	.bar i {
		display: block;
		height: 100%;
		background: var(--ca-brand-main);
	}
	.line {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px;
	}
	.timer,
	.gone {
		font-size: 12.5px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	.gone {
		color: var(--ca-text-primary);
	}
	.hint {
		margin: 0;
		font-size: 12.5px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
</style>
