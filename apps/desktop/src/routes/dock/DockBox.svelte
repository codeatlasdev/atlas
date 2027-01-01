<script lang="ts">
	/**
	 * An agent with no chat thread here (one in a terminal, or a crewmate): the last thing it said and a box that
	 * sends to it.
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { ArrowUp, Paperclip, X } from "@lucide/svelte";
	import { untrack } from "svelte";
	import { errText } from "#lib/api.ts";
	import { fileAt } from "#lib/chat/reach.ts";
	import { toSent } from "#lib/crew/attachments.ts";
	import { withCommandId } from "#lib/crew/commandId.ts";
	import { withPaths, type DockAgent, type DockAttachment } from "#lib/dock.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { baseName } from "#lib/openPath.ts";

	/** The most a crewmate takes of one file here. */
	const FILE_MAX = 20 * 1024 * 1024;

	let {
		agent,
		focus,
		files,
		ontaken,
	}: { agent: DockAgent; focus: number; files: string[]; ontaken: () => void } = $props();

	let text = $state("");
	let attached = $state<string[]>([]);
	let sent = $state<string>();
	let error = $state<string>();
	let busy = $state(false);
	let input = $state<HTMLTextAreaElement>();

	$effect(() => {
		if (focus && input) input.focus();
	});
	$effect(() => {
		if (!files.length) return;
		const more = files;
		untrack(() => {
			attached = [...new Set([...attached, ...more])];
			ontaken();
		});
	});

	/** A terminal reads a file by its path; a crewmate, which may be on another computer, gets its bytes. */
	async function deliver(words: string, paths: string[]) {
		if (agent.kind !== "crewmate") {
			const refs: DockAttachment[] = paths.map((path) => ({ path, kind: "screenshot" }));
			return invoke("dock_send", { tab: agent.tabId, text: withPaths(words, refs) });
		}
		const target = { ...(agent.hostKey ? { host: agent.hostKey } : {}), id: agent.crewmateId };
		const read = await Promise.all(
			paths.map(async (path) => {
				const file = await fileAt(path, FILE_MAX);
				return { name: baseName(path), mime: file.type, bytes: new Uint8Array(await file.arrayBuffer()) };
			}),
		);
		const attachments = await toSent(
			read,
			(cmd, args) => hostCall(cmd, args),
			() => crypto.randomUUID(),
			target,
		);
		await withCommandId(`dock:${agent.key}:${words}`, (command_id) =>
			hostCall("crewmate_task", {
				...target,
				prompt: words,
				source: "desktop",
				tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
				attachments,
				command_id,
			}),
		);
	}

	async function send() {
		const words = text.trim();
		if (busy || (!words && !attached.length)) return;
		busy = true;
		error = undefined;
		try {
			await deliver(words, attached);
			sent = words;
			text = "";
			attached = [];
		} catch (e) {
			error = errText(e);
		} finally {
			busy = false;
		}
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
		e.preventDefault();
		void send();
	}
</script>

<div class="said" aria-live="polite">
	{#if agent.lastMessage}
		<p>{agent.lastMessage}</p>
	{:else}
		<p class="dim">{m.tray_dock_page_nothing_said()}</p>
	{/if}
	{#if sent !== undefined}<p class="mine">{sent}</p>{/if}
</div>
{#if error}<p class="error" role="alert">{error}</p>{/if}
<div class="atlas-field chat-box box">
	{#if attached.length}
		<ul aria-label={m.tray_dock_page_attached_captures()}>
			{#each attached as path (path)}
				<li>
					<Paperclip size={12} aria-hidden="true" />
					<span title={path}>{baseName(path)}</span>
					<button
						onclick={() => (attached = attached.filter((p) => p !== path))}
						aria-label={m.tray_dock_page_remove_capture({ name: baseName(path) })}
					>
						<X size={12} />
					</button>
				</li>
			{/each}
		</ul>
	{/if}
	<div class="row">
		<textarea
			bind:this={input}
			bind:value={text}
			rows="2"
			{onkeydown}
			aria-label={m.tray_dock_page_message_to({ agent: agent.name })}
			placeholder={m.tray_dock_page_message_to({ agent: agent.name })}></textarea>
		<button
			class="send"
			disabled={busy || (!text.trim() && !attached.length)}
			onclick={() => void send()}
			aria-label={m.tray_dock_page_send()}
		>
			<ArrowUp size={16} />
		</button>
	</div>
</div>

<style>
	.said {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 12px 14px;
		user-select: text;
	}
	p {
		margin: 0 0 10px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		line-height: 1.5;
	}
	.dim {
		color: var(--ca-text-secondary);
	}
	.mine {
		margin-left: 40px;
		padding: 8px 10px;
		border-radius: 12px;
		background: color-mix(in oklab, var(--ca-text-primary) 7%, transparent);
	}
	.error {
		margin: 0 10px 8px;
		padding: 8px 12px;
		border-radius: 12px;
		background: color-mix(in oklab, var(--ca-semantic-error) 10%, transparent);
	}
	.box {
		margin: 0 10px 12px;
	}
	ul {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		margin: 0;
		padding: 8px 10px 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	.row {
		display: flex;
		align-items: flex-end;
		gap: 6px;
		padding: 6px;
	}
	textarea {
		flex: 1;
		min-width: 0;
		resize: none;
		padding: 4px 8px;
		border: 0;
		outline: none;
		background: none;
		font: inherit;
		line-height: 1.5;
		color: inherit;
	}
	button {
		padding: 0;
		border: 0;
		color: inherit;
		background: transparent;
		cursor: pointer;
	}
	.send {
		display: grid;
		place-items: center;
		width: 30px;
		height: 30px;
		border-radius: 50%;
		color: var(--ca-surface-base);
		background: var(--ca-text-primary);
	}
	.send:disabled {
		opacity: 0.3;
		cursor: default;
	}
</style>
