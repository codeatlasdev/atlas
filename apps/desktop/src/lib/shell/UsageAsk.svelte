<script lang="ts">
	/**
	 * The one offer of the usage signal (`atlas_core::usage`): Rust says when, at most once ever and never in the first
	 * days. Closing it is "no".
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import CornerNotice from "./CornerNotice.svelte";

	let open = $state(true);
	/** The exact message, once asked for. */
	let message = $state("");

	async function answer(on: boolean) {
		open = false;
		if (on) await invoke("usage_set", { on }).catch(() => {});
	}

	async function see() {
		const s = await invoke<{ message: unknown }>("usage_status");
		message = JSON.stringify(s.message, null, 2);
	}
</script>

{#if open}
	{#snippet act()}
		<Button size="sm" onclick={() => answer(true)}>{m.usage_signal_turn_on()}</Button>
		<Button size="sm" variant="glass" onclick={() => answer(false)}>{m.usage_signal_no()}</Button>
		<Button size="sm" variant="ghost" onclick={see}>{m.usage_signal_see()}</Button>
	{/snippet}
	<CornerNotice
		id="usage-ask"
		kind="alert"
		tone="info"
		title={m.usage_signal_ask_title()}
		actions={act}
		ondismiss={() => answer(false)}
	>
		<p>{m.usage_signal_ask_body()}</p>
		{#if message}<pre class="ca-selectable">{message}</pre>{/if}
	</CornerNotice>
{/if}

<style>
	p {
		margin: 0;
	}
	pre {
		margin: 8px 0 0;
		max-height: 160px;
		overflow: auto;
		font: 11px/1.5 var(--mono);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
</style>
