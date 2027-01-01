<script lang="ts">
	/** The channels of the open project, one row each, and the dialog that makes one. */
	import { Hash } from "@lucide/svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { channels } from "./channels.svelte.ts";
	import "#lib/shell/side/side.css";

	let { root, filter = "" }: { root: string; filter?: string } = $props();

	$effect(() => void channels.load(root));
	const needle = $derived(filter.trim().toLocaleLowerCase());
	const shown = $derived(channels.of(root).filter((c) => c.name.toLocaleLowerCase().includes(needle)));
</script>

{#if shown.length}
	<span class="side-title side-head">{m.channels_title()}</span>
	{#each shown as c (c.id)}
		{@const on = ws.view === "channel" && channels.selected === c.id}
		<button
			class="channel side-row"
			data-on={on || undefined}
			aria-current={on ? "true" : undefined}
			onclick={() => channels.show(c.id)}
		>
			<Hash size={13} aria-hidden="true" />
			<span class="name">{c.name}</span>
			{#if c.waiting}
				<span class="busy" role="img" aria-label={m.channels_state_working()}></span>
			{/if}
		</button>
	{/each}
{/if}

{#if channels.creating}
	<Lazy load={() => import("./NewChannel.svelte")} props={{}} />
{/if}

<style>
	.channel {
		display: flex;
		flex: none;
		align-items: center;
		gap: 7px;
		height: 28px;
		margin-left: 14px;
		padding: 0 10px 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-weight: 500;
	}
	.busy {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--ca-brand-main);
	}
</style>
