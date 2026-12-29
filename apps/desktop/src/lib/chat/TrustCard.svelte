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

	const KINDS: Record<string, { name: () => string; about: () => string }> = {
		hook: { name: () => m.chat_trust_hook(), about: () => m.chat_trust_hook_about() },
		mcp: { name: () => m.chat_trust_mcp(), about: () => m.chat_trust_mcp_about() },
		extension: { name: () => m.chat_trust_extension(), about: () => m.chat_trust_extension_about() },
		env: { name: () => m.chat_trust_env(), about: () => m.chat_trust_env_about() },
		allow: { name: () => m.chat_trust_allow(), about: () => m.chat_trust_allow_about() },
		helper: { name: () => m.chat_trust_helper(), about: () => m.chat_trust_helper_about() },
		config: { name: () => m.chat_trust_config(), about: () => m.chat_trust_config_about() },
	};
	/** What runs, by kind, in the order the folder listed them. */
	const groups = $derived(
		Object.entries(
			Object.groupBy(trust.runs, (run) => (Object.hasOwn(KINDS, run.kind) ? run.kind : "config")),
		),
	);
</script>

<Card title={trust.changed ? m.chat_trust_changed() : m.chat_trust_title()}>
	<p><bdi class="folder">{trust.folder}</bdi></p>
	<div class="groups">
		{#each groups as [kind, runs] (kind)}
			<section>
				<h4>{KINDS[kind]!.name()}</h4>
				<p>{KINDS[kind]!.about()}</p>
				<ul>
					{#each runs! as run, i (i)}
						<li>
							<span class="name">{run.name}</span>
							{#if run.new}<b>{m.chat_trust_new()}</b>{/if}
							{#if run.file}<span class="file">{run.file}</span>{/if}
							{#if run.command}<code class="ca-selectable">{run.command}</code>{/if}
						</li>
					{/each}
				</ul>
			</section>
		{/each}
	</div>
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
	/* No scroll of its own: the list scrolls with the thread, with no second box hiding lines. */
	.groups {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	h4 {
		margin: 0;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	ul {
		display: flex;
		flex-direction: column;
		gap: 6px;
		margin: 4px 0 0;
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
	.file {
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
