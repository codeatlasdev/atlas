<!--
	What was said, on the project's page, between the person, the person's agents of the project and its crewmates: the
	same records as the Agents' messages page. With `to`, the box that writes to one of them.
-->
<script lang="ts">
	import { Button, TextField, toast } from "@codeatlasdev/ui";
	import { invoke } from "@tauri-apps/api/core";
	import { errText } from "#lib/api.ts";
	import { takeFocus } from "#lib/dom/node.ts";
	import { m } from "#lib/i18n/m.ts";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import MailSlip from "#lib/mail/MailSlip.svelte";
	import type { AgentMail } from "#lib/mail/types.ts";
	import { mateEntry, projectTalk, tabEntry, type TalkMate, type TalkTab } from "#lib/place/talk.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	/** Who the box writes to: a crewmate of the project or one of the person's agents. */
	export type TalkTo = { mate: TalkMate } | { tab: TalkTab; label: string };

	let {
		mates,
		tabs,
		to = null,
		onclose,
	}: { mates: TalkMate[]; tabs: TalkTab[]; to?: TalkTo | null; onclose: () => void } = $props();

	$effect(() => {
		void mail.load();
	});

	const talk = $derived(projectTalk(mail.list, mail.names, mates, tabs));
	let all = $state(false);
	const shown = $derived(all ? talk : talk.slice(0, 3));

	const entry = $derived(
		to ? ("mate" in to ? mateEntry(mail.names, to.mate) : tabEntry(mail.names, to.tab)) : undefined,
	);
	const label = $derived(to ? ("mate" in to ? to.mate.name : to.label) : "");
	let text = $state("");
	let sending = $state(false);

	// Its name may have appeared since the last read.
	$effect(() => {
		if (to) void mail.loadNames().catch(() => {});
	});

	/** Again when another one is chosen while the box is open: `to` is read here. */
	const ready = (node: HTMLElement) => {
		if (to) takeFocus(node);
	};

	async function send(e: SubmitEvent) {
		e.preventDefault();
		const words = text.trim();
		if (!words || !entry || sending) return;
		sending = true;
		try {
			mail.put(await invoke<AgentMail>("agent_mail_send", { to: entry.name, text: words }));
			text = "";
			onclose();
		} catch (err) {
			toast.error(errText(err));
		} finally {
			sending = false;
		}
	}

	function everything() {
		mail.page = "messages";
		ws.view = "agents";
	}
</script>

{#if to || talk.length}
	<section aria-labelledby="talk-title">
		<h3 id="talk-title">{m.place_talk_title()}</h3>
		{#if to}
			<form onsubmit={send}>
				<div class="field">
					<TextField
						label={m.place_message_to({ name: label })}
						hideLabel
						placeholder={m.place_message_to({ name: label })}
						bind:value={text}
						{@attach ready}
					/>
				</div>
				<Button type="submit" size="sm" disabled={!entry || sending || !text.trim()}>
					{m.place_message_send()}
				</Button>
				<Button size="sm" variant="ghost" onclick={onclose}>{m.common_action_cancel()}</Button>
			</form>
			{#if !entry && mail.ready}<p class="none">{m.place_message_unlisted({ name: label })}</p>{/if}
		{/if}
		{#each shown as { pair, toMine } (pair.first.id)}
			<MailSlip
				{pair}
				heading={toMine
					? pair.first.kind === "ask"
						? m.place_asked_your(toMine)
						: m.place_told_your(toMine)
					: undefined}
			/>
		{/each}
		{#if talk.length > shown.length}
			<button class="more" onclick={() => (all = true)}
				>{m.place_talk_older({ count: talk.length - 3 })}</button
			>
		{/if}
		<button class="more" onclick={everything}>{m.place_talk_all()}</button>
	</section>
{/if}

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h3 {
		margin: 0;
		padding: 0 10px;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	form {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.field {
		flex: 1;
		min-width: 0;
	}
	.none {
		margin: 0;
		padding: 0 10px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.more {
		align-self: flex-start;
		border: 0;
		background: none;
		padding: 2px 10px;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.more:hover {
		color: var(--ca-text-primary);
	}
</style>
