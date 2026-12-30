<!-- Over a terminal, where there is no conversation: the last message of this agent and the way to all of them. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { mail } from "./mail.svelte.ts";
	import Party from "./Party.svelte";
	import { ofTab, stateOf } from "./view.ts";

	let { tab, onall = all }: { tab: Tab; onall?: () => void } = $props();

	$effect(() => {
		if (!mail.ready) void mail.load();
	});

	const last = $derived(tab.pty ? ofTab(mail.list, tab.pty).at(-1) : undefined);
	const view = $derived(last && stateOf(last));
	const out = $derived(last?.from_tab === tab.pty);

	function all() {
		mail.page = "messages";
		ws.view = "agents";
	}
</script>

{#if last && view}
	<div class="mail" role="note" aria-label={m.mail_between_agents()}>
		<span class="dir">{out ? m.mail_sent_to() : m.mail_from()}</span>
		<Party name={out ? last.to : last.from} tab={out ? last.to_tab : last.from_tab} here={tab.pty!} />
		<span class="text" title={last.text}>{last.text}</span>
		<span class="state {view.tone}" title={view.why}>{view.label}</span>
		<Button size="sm" variant="ghost" onclick={onall}>{m.mail_all()}</Button>
	</div>
{/if}

<style>
	.mail {
		display: flex;
		align-items: center;
		gap: 8px;
		flex: none;
		min-width: 0;
		height: 28px;
		padding: 0 4px 0 10px;
		font-size: 11.5px;
		white-space: nowrap;
		border-bottom: 1px dashed var(--ca-outline-default);
	}
	.dir {
		color: var(--ca-text-secondary);
	}
	.text {
		flex: 1;
		min-width: 6ch;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--ca-text-primary);
	}
	.state {
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.warning {
		color: var(--ca-semantic-warning);
	}
	.success {
		color: var(--ca-semantic-success);
	}
	.error {
		color: var(--ca-semantic-error);
	}
</style>
