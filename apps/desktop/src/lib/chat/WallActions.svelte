<!--
	The ways past a failed turn: when the engine said the limit ends, another engine that is ready, the message again, or
	the same session in a terminal. The box and what is in it are not touched.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { Engine } from "./picker.ts";
	import { wallOf } from "./wall.ts";

	let {
		why,
		resetsAt,
		agent,
		engines,
		onswitch,
		onsignin,
		onretry,
		onterminal,
	}: {
		why: string | undefined;
		/** Milliseconds, only when the engine said it. */
		resetsAt?: number | undefined;
		agent: string;
		engines: readonly Engine[];
		onswitch: (engine: Engine) => void;
		/** While the engine is signed out. */
		onsignin?: (() => void) | undefined;
		onretry?: (() => void) | undefined;
		onterminal?: (() => void) | undefined;
	} = $props();

	const wall = $derived(wallOf(why));
	const signin = $derived(wall === "signed_out" ? onsignin : undefined);
	/** Only one the app knows is ready. */
	const other = $derived(
		wall && engines.find((e) => e.id !== agent && e.state === "ready" && e.models.length),
	);
</script>

{#if wall === "limit" && resetsAt !== undefined}
	<p>{m.chat_finish_back_at({ time: dateTime(resetsAt, { dateStyle: "short", timeStyle: "short" }) })}</p>
{/if}
<div class="ways">
	{#if signin}
		<Button size="sm" onclick={signin}>{m.project_chat_sign_in()}</Button>
	{/if}
	{#if other}
		<Button size="sm" variant={signin ? "outlined" : "filled"} onclick={() => onswitch(other)}
			>{m.chat_finish_continue({ engine: other.name })}</Button
		>
	{/if}
	{#if onretry}
		<Button size="sm" variant="outlined" tone="neutral" onclick={onretry}>{m.common_action_retry()}</Button>
	{/if}
	{#if onterminal}
		<Button size="sm" variant="ghost" tone="neutral" onclick={onterminal}
			>{m.project_chat_open_terminal()}</Button
		>
	{/if}
</div>
{#if other}<p>{m.chat_finish_carries({ engine: other.name })}</p>{/if}

<style>
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.ways {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
</style>
