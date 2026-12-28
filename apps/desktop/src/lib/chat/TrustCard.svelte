<!--
	Before an engine first starts in a folder: what the folder would make it run, and yes or not now (amendment 3). The
	typed message waits; nothing has run.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import Card from "./Card.svelte";
	import type { Trust } from "./view.ts";

	let { trust, onanswer }: { trust: Trust; onanswer?: ((yes: boolean) => void) | undefined } = $props();

	const kindOf = (kind: string) =>
		kind === "hook"
			? m.chat_trust_hook()
			: kind === "mcp"
				? m.chat_trust_mcp()
				: kind === "extension"
					? m.chat_trust_extension()
					: kind === "env"
						? m.chat_trust_env()
						: kind === "allow"
							? m.chat_trust_allow()
							: kind === "helper"
								? m.chat_trust_helper()
								: m.chat_trust_config();
</script>

<Card title={trust.changed ? m.chat_trust_changed() : m.chat_trust_title()}>
	<p><bdi class="folder">{trust.folder}</bdi></p>
	<ul>
		{#each trust.runs as run, i (i)}
			<li>
				<span class="kind">{kindOf(run.kind)}</span>
				<span class="name">{run.name}</span>
				{#if run.new}<b>{m.chat_trust_new()}</b>{/if}
				{#if run.file}<span class="kind">{run.file}</span>{/if}
				{#if run.command}<code class="ca-selectable">{run.command}</code>{/if}
			</li>
		{/each}
	</ul>
	<p>{m.chat_trust_note()}</p>
	{#if onanswer}
		<div class="actions">
			<Button size="sm" onclick={() => onanswer(true)}>{m.chat_trust_yes()}</Button>
			<Button size="sm" variant="outlined" tone="neutral" onclick={() => onanswer(false)}
				>{m.chat_trust_no()}</Button
			>
		</div>
	{/if}
</Card>

<style>
	p {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.folder,
	code {
		font-family: var(--mono);
	}
	ul {
		display: flex;
		flex-direction: column;
		gap: 6px;
		max-height: 220px;
		overflow-y: auto;
		margin: 0;
		padding: 0;
		list-style: none;
		font-size: 13px;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		align-items: baseline;
		gap: 4px 8px;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.kind {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	code {
		flex-basis: 100%;
		padding: 4px 8px;
		border-radius: 6px;
		background: var(--ca-surface-sunken);
		font-size: 12px;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
</style>
