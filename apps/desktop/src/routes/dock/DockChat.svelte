<script lang="ts">
	/**
	 * A project chat in the popover: the app's own chat (`lib/chat/Chat.svelte`) over the same conversation the main
	 * window shows, so what is said here is there too.
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { onMount, untrack } from "svelte";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import Chat from "#lib/chat/Chat.svelte";
	import type Composer from "#lib/chat/Composer.svelte";
	import { takesKeys } from "#lib/chat/takesKeys.ts";
	import type { PictureRef } from "#lib/chat/wire.ts";
	import { dockChat, dockPictures } from "#lib/dockChat.svelte.ts";
	import type { DockAgent } from "#lib/dock.ts";
	import { m } from "#lib/i18n/m.ts";
	import { kbd } from "#lib/keys.ts";
	import { ChatMenu } from "#lib/projectChat/chatMenu.svelte.ts";

	let {
		agent,
		focus,
		files,
		ontaken,
		onopen,
		onclose,
	}: {
		agent: DockAgent;
		/** Moves when the box should take the keys. */
		focus: number;
		/** Captures for the box, until it takes them. */
		files: string[];
		ontaken: () => void;
		/** Something only the app does: a file, a terminal, a sign-in. */
		onopen: () => void;
		onclose: () => void;
	} = $props();

	const live = untrack(() => dockChat(agent.conversation!));
	const c = live.conversation;
	let chat = $state<Chat>();
	let box = $state<ReturnType<typeof Composer>>();
	const menu = new ChatMenu();

	/** Read again after every change of the conversation. */
	const v = <T,>(read: () => T): T => (live.version, read());
	const turns = $derived(v(() => c.turns));
	const working = $derived(v(() => c.running !== undefined));
	const offline = $derived(v(() => c.offline));
	const label = $derived(builtinAgent(v(() => c.agent) || agent.agent)?.label ?? agent.agent);

	let paths = $state.raw<string[]>([]);
	// Again when a turn ends: what it made can be named with `@`.
	$effect(() => {
		if (working || !agent.worktreeId) return;
		void invoke<string[]>("git_files", { id: agent.worktreeId }).then(
			(f) => (paths = f),
			() => {},
		);
	});

	onMount(() => {
		void c.open().then(() => menu.read(() => c.commands()));
	});
	$effect(() => (focus && box ? takesKeys(box) : undefined));
	$effect(() => {
		if (!box || !files.length) return;
		const sent = files;
		untrack(() => {
			void box!.link(sent);
			ontaken();
		});
	});

	async function read(hash: string, thumb: boolean) {
		const r = await c.picture(hash, thumb);
		if (!r.data) throw { state: r.state };
		const bytes = Uint8Array.from(atob(r.data), (x) => x.charCodeAt(0));
		return new Blob([bytes], { type: r.media ?? "" });
	}
	const keyed = (picture: PictureRef, size: "thumb" | "full") =>
		[`${c.id}:${picture.hash}:${size}`, () => read(picture.hash, size === "thumb")] as const;

	async function refuse() {
		const back = await c.trust(false);
		if (back?.text || back?.images.length) chat?.write(back.text, back.images);
	}
</script>

{#if v(() => c.error) && !offline}
	<p class="error" role="alert">{v(() => c.error)}</p>
{/if}
{#snippet empty()}
	<p class="empty">{m.tray_dock_page_message_to({ agent: agent.name })}</p>
{/snippet}

<Chat
	empty={turns.length ? undefined : empty}
	bind:this={chat}
	bind:box
	{turns}
	options={{ offline, folder: v(() => c.cwd) }}
	files={{ root: agent.cwd, open: onopen, openAny: onopen, reads: () => true }}
	loadPicture={(picture, size) => dockPictures.get(...keyed(picture, size))}
	readPicture={(picture) => dockPictures.blob(...keyed(picture, "full"))}
	actions={{
		openChild: onopen,
		retry: (turn) => void c.retry(turn),
		edit: (turn) => void c.takeBack(turn).then((back) => back && chat?.write(back.text, back.images)),
		continue: () => void c.send(m.common_action_continue()),
		terminal: onopen,
		trust: (_, yes) => (yes ? void c.trust(true) : void refuse()),
	}}
	decisions={{
		asks: v(() => [...c.asks.values()]),
		cwd: v(() => c.cwd),
		engine: label,
		place: agent.project,
		allow: (req, always) => void c.allow(req, true, always),
		deny: (req, reason, images) => c.deny(req, reason, images),
		reply: (ask, answers) => c.reply(ask, answers),
		dismiss: (ask) => void c.dismiss(ask),
		openFile: onopen,
	}}
	composer={{
		draftKey: c.id,
		working,
		answering: v(() => !!c.question()),
		blocked: offline
			? { title: m.project_chat_offline(), readOnly: true }
			: v(() => c.options.signed_in === false)
				? {
						title: m.chat_signed_out({ engine: label }),
						action: m.tray_dock_page_open_in_atlas(),
						onaction: onopen,
					}
				: undefined,
		queue: v(() => c.waiting),
		paused: v(() => c.paused),
		stopped: turns.at(-1)?.turn?.phase === "cancelled",
		commands: menu.commands,
		files: paths,
		// Escape closes the popover, as everywhere in the dock; the button stops the turn.
		onescape: () => (onclose(), true),
		says: () =>
			!working
				? undefined
				: c.capabilities.steer
					? m.chat_steer_hint({ key: kbd("cmd-enter") })
					: m.chat_send_queues(),
		engine: label,
		pictures: v(() => c.capabilities.images) !== false,
		context: v(() => c.context),
		onsend: (text, images) =>
			c.send(
				text,
				images.filter((i) => i.url),
			),
		onstop: () => void c.stop(),
		onqueue: (q) => void c.requeue(q),
		onedit: (q) => c.takeQueued(q),
		onsendnow: v(() => c.capabilities.steer) ? (q) => void c.sendNow(q) : undefined,
		onsteer: v(() => c.capabilities.steer) ? (text, images) => c.steer(text, images) : undefined,
		onresume: () => void c.unpause(),
	}}
/>

<style>
	.empty {
		margin: auto;
		padding: 20px;
		color: var(--ca-text-secondary);
		text-align: center;
	}
	.error {
		margin: 0;
		padding: 6px 12px;
		font-size: 12px;
		background: color-mix(in oklab, var(--ca-semantic-error) 10%, transparent);
	}
</style>
