<!--
	A project conversation: the shared chat over hostd's `chat_*` commands. Opening reads the record only; the engine
	starts with the first message. The header hands the same session to a terminal.
-->
<script lang="ts">
	import { onDestroy, onMount, untrack, type ComponentProps } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { CornerLeftUp, SquareTerminal, UserPen } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import Helpers from "#lib/projectChat/Helpers.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import Chat from "#lib/chat/Chat.svelte";
	import HostNotice from "#lib/components/HostNotice.svelte";
	import { hostHealth } from "#lib/hostHealth.svelte.ts";
	import ModePill from "#lib/chat/ModePill.svelte";
	import MailSlip from "#lib/mail/MailSlip.svelte";
	import { mail } from "#lib/mail/mail.svelte.ts";
	import { ofTab, pairs, placePairs, withMail, type Pair } from "#lib/mail/view.ts";
	import WallActions from "#lib/chat/WallActions.svelte";
	import { wallOf } from "#lib/chat/wall.ts";
	import { provideFinish } from "#lib/chat/finishPlace.ts";
	import { finishOf } from "#lib/projectChat/finish.ts";
	import type { ChildItem } from "#lib/chat/model.ts";
	import { loadDraft, saveDraft, type Attachment } from "#lib/chat/draft.ts";
	import type { Selection, Engine } from "#lib/chat/picker.ts";
	import { cutFiles, titleOf } from "#lib/chat/files.ts";
	import { helperRun } from "#lib/chat/helperRun.ts";
	import HelperView from "#lib/chat/HelperView.svelte";
	import type { PictureRef } from "#lib/chat/wire.ts";
	import { relativeTo } from "#lib/openPath.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { errText } from "#lib/api.ts";
	import { openPath } from "#lib/ctl.ts";
	import { host, hostCall } from "#lib/host.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import {
		engines,
		goChat,
		liveChat,
		loadEngines,
		nextWaiting,
		openChat,
		pictures,
		releaseChat,
		toTerminal,
		waitingElsewhere,
	} from "#lib/projectChat/chats.svelte.ts";
	import { defaultMode, modeMeaning } from "#lib/chat/modes.ts";
	import Asides from "#lib/projectChat/Asides.svelte";
	import { ChatMenu, ownCommands } from "#lib/projectChat/chatMenu.svelte.ts";
	import { factsOf } from "#lib/projectChat/facts.ts";
	import { Points } from "#lib/projectChat/points.svelte.ts";
	import { FolderFacts } from "#lib/projectChat/folderFacts.svelte.ts";
	import RecentSessions from "#lib/projectChat/RecentSessions.svelte";
	import SessionPicker from "#lib/projectChat/SessionPicker.svelte";
	import { listSessions, foldersOf, usable, type From, type Session } from "#lib/projectChat/sessions.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { toast } from "@codeatlasdev/ui";
	import { openFile, worktreeFiles } from "#lib/stores/files.svelte.ts";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { proposeName, typedNames } from "#lib/branchName.ts";
	import Moving from "#lib/projectChat/Moving.svelte";
	import PlaceChips from "#lib/projectChat/PlaceChips.svelte";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import {
		keepWhere,
		moveToProject,
		moveToWorktree,
		whereOf,
		type Held,
		type Where,
	} from "#lib/projectChat/where.ts";

	let { tab, focused = false }: { tab: Tab; focused?: boolean } = $props();

	const live = untrack(() => liveChat(tab.conversation!));
	const c = live.conversation;
	let chat = $state<Chat>();
	provideFinish(
		untrack(() =>
			finishOf(
				() => tab.worktreeId,
				() => v(() => c.turns.at(-1)?.input.id),
			),
		),
	);
	let ready = $state(false);
	let files = $state<string[]>([]);
	/** A move to the terminal that waits for the person's choice, or for the turn to end. */
	let leaving = $state<"ask" | "wait">();

	/** Read again after every change of the conversation. */
	const v = <T,>(read: () => T): T => (live.version, read());
	// The live row names who is at work.
	const turns = $derived(
		v(() =>
			c.turns.map((t) =>
				// The first message of all: the engine it waits for is named before it says anything.
				t.input.id === c.running || (c.turns.length === 1 && t.input.sent?.state === "sending")
					? { ...t, input: { ...t.input, engine: label } }
					: t,
			),
		),
	);
	const working = $derived(v(() => c.running !== undefined));
	/** The messages between this agent and others, each where it happened among the turns. */
	const talk = $derived(pairs(ofTab(mail.list, c.id)));
	const placed = $derived(
		placePairs(
			turns.map((t) => ({ id: t.input.id, startedAt: t.turn?.startedAt ?? t.input.sent?.at })),
			talk,
		),
	);
	const shownTurns = $derived(talk.length ? withMail(turns, placed) : turns);
	const agent = $derived(v(() => c.agent || tab.agent || ""));
	const label = $derived(builtinAgent(agent)?.label ?? agent);
	const offline = $derived(v(() => c.offline) || ws.hostDown);
	const question = $derived(v(() => c.question()));
	const engine = $derived(engines.list.find((e) => e.id === agent));
	/** What the conversation is about: its first words. The tab says it, with the engine as its logo. */
	const about = $derived.by(() => {
		const first = titleOf(turns[0]?.input.sent?.text ?? "");
		if (!first) return undefined;
		return first.length > 48 ? `${first.slice(0, 47).trimEnd()}…` : first;
	});
	$effect(() => {
		if (about && tab.label !== about) tab.label = about;
	});
	const signedOut = $derived(v(() => c.options.signed_in === false) || engine?.state === "signed_out");
	const selection = $derived<Selection>(
		v(() => ({
			engine: agent,
			// Unknown until the engine says: showing one of the list would claim it runs.
			model: c.options.model ?? "",
			...(c.options.effort ? { effort: c.options.effort } : {}),
		})),
	);
	/** hostd runs without its chat, and refuses everything of it. */
	const chatOff = $derived(hostHealth.off.some((o) => o.part === "chat"));
	/** The first read failed: nothing can be sent into a conversation that is not known. */
	const unopened = $derived(v(() => !!c.error && !c.synced) && !offline && !chatOff);
	const blocked = $derived(
		offline
			? { title: m.project_chat_offline(), readOnly: true }
			: unopened
				? {
						title: m.project_chat_open_failed(),
						held: true,
						action: m.common_action_retry(),
						onaction: () => void c.open(),
					}
				: leaving === "wait"
					? { title: m.project_chat_waiting_turn(), readOnly: true }
					: signedOut && wallOf(turns.at(-1)?.input.error?.detail) === "signed_out"
						? // The card in the thread says it and holds the ways out.
							{ title: m.chat_finish_sign_in_first(), held: true }
						: signedOut
							? {
									title: m.chat_signed_out({ engine: label }),
									action: m.project_chat_sign_in(),
									onaction: () => engine && fix(engine),
								}
							: undefined,
	);

	/** Where the next key belongs to what has the focus: a field being written in, a tab list walked by keys, a dialog. */
	const KEEPS = "input, textarea, select, [contenteditable], [role=tab], [role=dialog] *, [role=menu] *";
	// In front, its box takes the next key, as a terminal does.
	$effect(() => {
		if (!focused || !chat) return;
		const box = chat;
		const frame = requestAnimationFrame(() => {
			const at = document.activeElement;
			if (at?.matches(KEEPS) && at.checkVisibility?.({ visibilityProperty: true }) !== false) return;
			box.focus();
		});
		return () => cancelAnimationFrame(frame);
	});

	// The kept copy of the last conversation does not wait for hostd.
	$effect(() => {
		if (turns.length) ready = true;
	});

	onMount(() => {
		if (!mail.ready) void mail.load();
		void c.open().then(async () => {
			// hostd keeps the draft; the box reads it through the app's own copy.
			const kept = await c.keptDraft();
			const local = loadDraft(c.id);
			if (kept && !local.text && !local.images.length)
				saveDraft(c.id, {
					text: kept.text,
					images: await c.attachments(kept.images ?? []).catch(() => []),
				});
			ready = true;
			if (c.turns.length || gone) return;
			folder = new FolderFacts(tab.worktreeId);
			recent = await lastSessions().catch(() => []);
		});
		void loadEngines();
	});
	// Again when a turn ends: what it made can be opened.
	$effect(() => {
		if (!working) void worktreeFiles(tab.worktreeId).then((f) => (files = f));
	});

	const RECENT = 4;
	/** The last other sessions of this folder, or of the project when it has none; `undefined` while hostd is asked. */
	let recent = $state.raw<Session[]>();
	async function lastSessions() {
		for (const scope of ["workspace", "project"] as const) {
			const { sessions } = await listSessions({ cwds: foldersOf(tab.worktreeId, scope), limit: RECENT + 1 });
			const others = sessions.filter((s) => usable(s) && s.conversation !== c.id);
			if (others.length) return others.slice(0, RECENT);
		}
		return [];
	}
	let picking = $state(false);
	/** What the folder says, watched only for a conversation with no messages. */
	let folder = $state<FolderFacts>();
	let gone = false;
	onDestroy(() => {
		gone = true;
		folder?.stop();
	});
	$effect(() => {
		if (!turns.length) return;
		folder?.stop();
		folder = undefined;
	});
	const facts = $derived(
		folder && !turns.length
			? factsOf(
					{
						failed: folder.failed,
						status: folder.status,
						numstat: folder.numstat,
						pr: folder.pr,
					},
					// In the box, to be read and sent by the person.
					(text) => chat?.write(text),
				)
			: [],
	);
	/** The folder and the sessions both answered: they are shown in one go, so neither pushes the other down. */
	const known = $derived(!!folder?.settled && !!recent);
	const modeNow = $derived(v(() => c.options.mode ?? defaultMode(c.options.modes ?? [])));
	const rules = $derived(modeNow && modeMeaning(modeNow));

	let typed: ReturnType<typeof setTimeout> | undefined;
	/** hostd was told of the first words of this message: it starts the engine then, so the send does not wait for it. */
	let begun = false;
	function keep(d: { text: string; images: Attachment[] }) {
		clearTimeout(typed);
		// Pictures not read back from disk yet have no bytes: hostd keeps the draft it has until they do.
		if (d.images.some((i) => !i.url)) return;
		const some = !!d.text || d.images.length > 0;
		if (some && !begun) void c.keepDraft(d.text, d.images);
		else typed = setTimeout(() => void c.keepDraft(d.text, d.images), 400);
		begun = some;
	}

	/** The terminal opened to install or sign in: when it ends, the engines are asked again. */
	let fixing = $state<string>();
	$effect(() => {
		const id = fixing;
		if (!id) return;
		const t = ws.doc.tabs.find((x) => x.id === id);
		if (t && !(t.pty && ws.exited[t.pty] !== undefined)) return;
		fixing = undefined;
		void loadEngines(true).then(() => c.signedInAgain());
	});

	/** A terminal where the person installs or signs in: the engine's own screen does both. */
	async function fix(of: Engine) {
		const def = builtinAgent(of.id);
		if (!def) return;
		const missing = of.state === "missing";
		const t = await ws.newTerminal(tab.worktreeId, {
			label: def.label,
			...(missing ? {} : { argv: [def.bin] }),
		});
		fixing = t?.id;
		// Typed, not run: the person presses Enter.
		if (t?.pty && missing) await host.ptyWrite(t.pty, def.install);
	}

	async function send(text: string, images: Attachment[]) {
		clearTimeout(typed);
		c.draft = null;
		const held = images.filter((i) => i.url);
		if (offersWhere && where === "new") return void elsewhere({ text, images: held });
		await c.send(text, held);
	}

	/** An empty chat of a git repository on this computer says where it will work. */
	const repo = $derived(ws.worktree(tab.worktreeId)?.repoId ?? "");
	const offersWhere = $derived(
		ready &&
			!unopened &&
			!turns.length &&
			!ws.worktree(tab.worktreeId)?.hostId &&
			store.projects.some((p) => p.id === repo && p.kind !== "folder"),
	);
	let chosen = $state<Where>();
	const where = $derived(chosen ?? whereOf(repo));
	/** The branch name the person wrote; until then it follows the message. */
	let branch = $state(untrack(() => typedNames.get(c.id)));
	let written = $state(untrack(() => loadDraft(c.id).text));
	/** An empty chat gives its place to the session that is picked. */
	const from = $derived<From>({
		worktreeId: tab.worktreeId,
		groupId: tab.groupId,
		instead: turns.length || written ? undefined : tab,
	});
	const proposed = $derived(branch ?? proposeName(cutFiles(written).text));
	/** The worktree being created, and what was sent since: it goes there. */
	let moving = $state<{ name: string; held: Held[] }>();

	async function elsewhere(message: Held) {
		if (moving) return void moving.held.push(message);
		const name = proposed || proposeName(cutFiles(message.text).text) || "chat";
		moving = { name, held: [message] };
		const { held } = moving;
		if (await moveToWorktree(tab, agent, name, held)) return;
		moving = undefined;
		// Why it failed was said; the words go back to the box.
		chat?.write(
			held.map((h) => h.text).join("\n"),
			held.flatMap((h) => h.images),
		);
	}

	async function choose(next: Selection) {
		if (next.engine !== agent) {
			await c.switchEngine(next.engine, next.model);
			if (c.agent !== next.engine) return;
			tab.agent = next.engine;
			return;
		}
		await c.setOptions({
			...(next.model !== selection.model ? { model: next.model } : {}),
			...(next.effort && next.effort !== selection.effort ? { effort: next.effort } : {}),
		});
	}

	/** Where the reader was: the view is rebuilt after a visit to the terminal. */
	let transcript = $state<ComponentProps<typeof Chat>["transcript"]>();
	onDestroy(() => (live.place = transcript?.position()));
	// After the tab left the document, not while it is only being drawn elsewhere.
	onDestroy(() => queueMicrotask(() => releaseChat(c.id)));
	async function read(hash: string, thumb: boolean) {
		const r = await c.picture(hash, thumb);
		if (!r.data) throw { state: r.state };
		const bytes = Uint8Array.from(atob(r.data), (x) => x.charCodeAt(0));
		return new Blob([bytes], { type: r.media ?? "" });
	}
	const keyed = (picture: PictureRef, size: "thumb" | "full") =>
		[`${c.id}:${picture.hash}:${size}`, () => read(picture.hash, size === "thumb")] as const;
	const load = (picture: PictureRef, size: "thumb" | "full") => pictures.get(...keyed(picture, size));
	const full = (picture: PictureRef) => pictures.blob(...keyed(picture, "full"));

	function leave() {
		if (!v(() => c.capabilities.terminal)) return;
		if (working) leaving = "ask";
		else void toTerminal(tab);
	}

	let asides = $state<Asides>();
	const menu = new ChatMenu();
	$effect(() => {
		// Another list: the engine said its own, another engine has the chat, or what it said outside a project came.
		void [v(() => c.options.menu), agent, engines.list.find((e) => e.id === agent)?.state];
		if (ready) void menu.read(() => c.commands());
	});
	const pointed = new Points(
		untrack(() => tab.worktreeId),
		c.id,
	);
	/** A server still starting when the list was read last is asked about again. */
	function point() {
		void pointed.read();
		void menu.read(() => c.commands());
	}
	const own = $derived(
		ownCommands({
			empty: !turns.length,
			working,
			fresh: () => void openChat(tab.worktreeId, agent, { groupId: tab.groupId }),
			sessions: () => (picking = true),
			terminal: v(() => c.capabilities.terminal) ? leave : undefined,
			stop: () => void c.stop(),
			aside: v(() => c.capabilities.aside) ? (question) => asides?.ask(question) : undefined,
			engine: label,
		}),
	);

	/** hostd waits for the turn and keeps the queue from starting the next one. */
	let waits = 0;
	async function afterTurn() {
		const mine = ++waits;
		leaving = "wait";
		await toTerminal(tab, "wait", () => mine !== waits);
		if (mine === waits) leaving = undefined;
	}
	function stay() {
		if (leaving === "wait") void c.stay();
		waits++;
		leaving = undefined;
	}

	async function refuse() {
		const back = await c.trust(false);
		if (back?.text || back?.images.length) chat?.write(back.text, back.images);
	}

	/** The helper whose own run fills the pane; the conversation stays under it, where it was. */
	let opened = $state<string>();
	const helper = $derived(opened === undefined ? undefined : helperRun(turns, opened, label));

	/** This computer's files are not those of a conversation that runs on another one; its own folder is read over there. */
	const away = $derived(!!ws.worktree(tab.worktreeId)?.hostId);
	const reads = (path: string) =>
		!away || relativeTo(ws.worktree(tab.worktreeId)?.path ?? c.cwd, path) !== null;
	const openAny = (path: string) => void openPath(path).catch((e) => toast.error(errText(e)));

	/** Every helper the conversation had, across its turns. */
	const helpers = $derived(
		turns.flatMap((t) =>
			(t.turn?.items ?? []).filter((i): i is ChildItem => i.kind === "child" && i.childKind !== "background"),
		),
	);
	/** One that is a conversation of its own opens as one; the others, over this one. */
	function openHelper(child: ChildItem) {
		if (child.chat) void goChat(child.chat, tab);
		else opened = child.id;
	}
	const profile = $derived(v(() => c.profile));
	const parent = $derived(v(() => c.parent));
	let profiling = $state(false);

	/** No engine stops one of its own helpers alone: stopping it is stopping the turn, and that is said first. */
	async function stopHelper(child: ChildItem) {
		if (child.chat)
			return void hostCall("chat_stop", { conversation: child.chat }).catch((e) => toast.error(errText(e)));
		if (!working) return void toast.info(m.project_chat_helper_no_stop());
		const yes = await confirmDialog(m.project_chat_helper_stop_title({ name: child.name }), {
			description: m.project_chat_helper_stop_description(),
			confirmLabel: m.project_chat_stop_now(),
			destructive: true,
		});
		if (yes) await c.stop();
	}

	$effect(() => {
		addEventListener("atlas:chat-terminal", onswitch);
		return () => removeEventListener("atlas:chat-terminal", onswitch);
	});

	// hostd, or its chat, went away and came back without this window hearing a reconnect.
	let wasDown = false;
	$effect(() => {
		const down = ws.hostDown || chatOff;
		if (wasDown && !down) void c.open();
		wasDown = down;
	});

	function onswitch(e: Event) {
		if ((e as CustomEvent<string>).detail === tab.id) leave();
	}
</script>

{#snippet slips(list: Pair[] | undefined)}
	{#each list ?? [] as pair (pair.first.id)}
		<div class="slip-row"><MailSlip {pair} here={c.id} /></div>
	{/each}
{/snippet}
{#snippet mailBefore(id: string)}{@render slips(placed.before.get(id))}{/snippet}
{#snippet mailAfter(id: string)}{@render slips(placed.after.get(id))}{/snippet}
{#snippet mailOnly()}
	<div class="mail-only">{@render slips(talk)}</div>
{/snippet}

<div class="project-chat">
	<!-- Under the helper nothing takes focus or a press. -->
	<div class="behind" inert={!!helper}>
		<header>
			{#if parent}
				<Button
					size="sm"
					variant="ghost"
					tone="neutral"
					title={m.project_chat_parent_about()}
					onclick={() => void goChat(parent, tab)}
				>
					{#snippet leading()}<CornerLeftUp size={13} />{/snippet}
					{m.project_chat_parent()}
				</Button>
			{/if}
			{#if profile.look}<CrewmateFace
					seed={c.id}
					look={profile.look}
					state={working ? "working" : "idle"}
					size={20}
				/>{/if}
			<AgentLogo {agent} size={14} />
			<span class="name"
				>{[profile.name, about ?? (profile.name ? undefined : label)].filter(Boolean).join(" · ")}</span
			>
			<span class="grow"></span>
			{#if helpers.length}<Helpers {helpers} {agent} onopen={openHelper} />{/if}
			{#if !offline && !chatOff && !unopened}
				<Button
					size="sm"
					variant="ghost"
					tone="neutral"
					title={m.project_chat_profile_about()}
					onclick={() => (profiling = true)}
				>
					{#snippet leading()}<UserPen size={13} />{/snippet}
					{m.project_chat_profile()}
				</Button>
			{/if}
			{#if v(() => c.capabilities.terminal)}
				<Button
					size="sm"
					variant="ghost"
					tone="neutral"
					title={shortcutFor("atlas::ToggleChatTerminal")}
					disabled={offline}
					onclick={leave}
				>
					{#snippet leading()}<SquareTerminal size={13} />{/snippet}
					{m.project_chat_open_terminal()}
				</Button>
			{/if}
			<!-- Last: what the engine can do is known later, and nothing here moves when it is. -->
			<SessionPicker {from} self={c.id} bind:open={picking} />
		</header>
		<HostNotice part="chat" />
		{#if leaving}
			<div class="choice" role="alertdialog" aria-label={m.project_chat_working_choice()}>
				<span>{leaving === "wait" ? m.project_chat_waiting_turn() : m.project_chat_working_choice()}</span>
				{#if leaving === "ask"}
					<Button size="sm" onclick={() => void afterTurn()}>{m.project_chat_after_turn()}</Button>
					<Button
						size="sm"
						variant="outlined"
						tone="neutral"
						onclick={() => {
							leaving = undefined;
							void toTerminal(tab, "stop");
						}}>{m.project_chat_stop_now()}</Button
					>
				{/if}
				<Button size="sm" variant="ghost" onclick={stay}>{m.common_action_cancel()}</Button>
			</div>
		{/if}
		<!-- With the chat off in hostd, the notice above says what every refusal would. -->
		{#if v(() => c.error) && !offline && !chatOff}
			{#if unopened}
				<details class="error">
					<summary>{m.common_details()}</summary>
					{v(() => c.error)}
				</details>
			{:else}
				<div class="error" role="alert">{v(() => c.error)}</div>
			{/if}
		{/if}
		{#if ready}
			<Chat
				bind:this={chat}
				bind:transcript
				turns={shownTurns}
				options={{ offline, folder: c.cwd }}
				empty={talk.length ? mailOnly : undefined}
				project={{
					facts: known ? facts : [],
					recent: known && recent?.length ? recentList : undefined,
					rules,
				}}
				files={{
					root: ws.worktree(tab.worktreeId)?.path,
					open: (path, line) => openFile(tab.worktreeId, path, line),
					openAny,
					reads,
				}}
				place={live.place}
				loadPicture={load}
				readPicture={full}
				onstopchild={(child) => void stopHelper(child)}
				actions={{
					openChild: openHelper,
					retry: (turn) => void c.retry(turn),
					edit: (turn) => void c.takeBack(turn).then((back) => back && chat?.write(back.text, back.images)),
					continue: () => void c.send(m.common_action_continue()),
					terminal: v(() => c.capabilities.terminal) ? leave : undefined,
					trust: (_, yes) => (yes ? void c.trust(true) : void refuse()),
				}}
				decisions={{
					asks: v(() => [...c.asks.values()]),
					cwd: v(() => c.cwd),
					engine: label,
					place: [ws.worktree(tab.worktreeId)?.name, ws.worktree(tab.worktreeId)?.branch]
						.filter(Boolean)
						.join(" · "),
					allow: (req, always) => void c.allow(req, true, always),
					deny: (req, reason, images) => c.deny(req, reason, images),
					reply: (ask, answers) => c.reply(ask, answers),
					dismiss: (ask) => void c.dismiss(ask),
					openFile: openAny,
					next: v(() => waitingElsewhere(c.id)) ? () => nextWaiting(c.id) : undefined,
				}}
				{beside}
				snippets={{ errorActions: wall, turnBefore: mailBefore, turnAfter: mailAfter }}
				composer={{
					draftKey: c.id,
					working,
					answering: !!question,
					blocked,
					queue: v(() => c.waiting),
					paused: v(() => c.paused),
					stopped: turns.at(-1)?.turn?.phase === "cancelled",
					files,
					points: pointed.list(menu.servers, label),
					onpoint: point,
					commands: menu.commands,
					own,
					engine: label,
					note: menu.partial ? m.chat_menu_not_here({ engine: label }) : undefined,
					pictures: v(() => c.capabilities.images) !== false,
					nolinks: away ? m.chat_file_elsewhere() : undefined,
					context: v(() => c.context),
					models: engines.list.length
						? {
								engines: engines.list,
								selection,
								onselect: (next) => void choose(next),
								onrefresh: () => void loadEngines(true),
								onfix: (e) => void fix(e),
							}
						: undefined,
					pills: modeNow && v(() => c.options.modes?.length) ? modes : undefined,
					onsend: send,
					ondraft: (d) => {
						written = d.text;
						keep(d);
					},
					above: moving ? creating : undefined,
					place: ready && !unopened && !turns.length && !moving ? chips : undefined,
					onstop: () => void c.stop(),
					onescape: () => asides?.escape() ?? false,
					onqueue: (q) => void c.requeue(q),
					onedit: (q) => c.takeQueued(q),
					onsendnow: v(() => c.capabilities.steer) ? (q) => void c.sendNow(q) : undefined,
					onsteer: v(() => c.capabilities.steer) ? (text, images) => c.steer(text, images) : undefined,
					onresume: () => void c.unpause(),
				}}
			/>
		{/if}
	</div>
	{#if helper}
		<HelperView
			run={helper}
			options={{ keepOpen: true, offline, folder: c.cwd }}
			conversation={c.id}
			engine={label}
			way={v(() => c.capabilities.helpers)}
			{offline}
			tell={(id, text) => c.helpers.tell(id, text)}
			passOn={(text) => c.helpers.passOn(text)}
			onopen={(id) => (opened = id)}
			onback={() => (opened = undefined)}
		/>
	{/if}
</div>

{#if profiling}
	<Lazy
		load={() => import("#lib/projectChat/ProfileDialog.svelte")}
		props={{ conversation: c, onclose: () => (profiling = false) }}
	/>
{/if}

{#snippet beside()}
	<Asides
		bind:this={asides}
		asides={v(() => c.asides)}
		engine={label}
		onask={(id, question, after) => c.ask(id, question, after)}
		onstop={(id) => void c.stopAsking(id)}
		onbring={(words) => chat?.write(words)}
		onclose={() => chat?.focus()}
	/>
{/snippet}

{#snippet recentList()}
	<RecentSessions sessions={recent!} {from} onall={() => (picking = true)} />
{/snippet}

{#snippet creating()}<Moving name={moving!.name} held={moving!.held.map((h) => h.text)} />{/snippet}

{#snippet chips()}
	<PlaceChips
		worktreeId={tab.worktreeId}
		where={offersWhere ? where : undefined}
		name={proposed}
		onwhere={(next) => {
			chosen = next;
			keepWhere(repo, next);
		}}
		onname={(next) => typedNames.set(c.id, (branch = next))}
		onproject={(id) => {
			shell.select(id);
			void moveToProject(tab, agent, id);
		}}
	/>
{/snippet}

{#snippet modes()}
	<ModePill
		mode={modeNow!}
		isDefault={v(() => !c.options.mode)}
		modes={v(() => c.options.modes ?? [])}
		onchange={(mode) => void c.setOptions({ mode })}
	/>
{/snippet}

{#snippet wall(turn: string)}
	{@const data = turns.find((t) => t.input.id === turn)}
	{#if data && data === turns.at(-1)}
		<WallActions
			why={data.input.error?.detail}
			resetsAt={data.turn?.resetsAt}
			{agent}
			engines={engines.list}
			onsignin={signedOut && engine ? () => void fix(engine) : undefined}
			onswitch={(e) => void choose({ engine: e.id, model: e.models[0]!.id })}
			onretry={data.input.sent && (() => void c.again(turn))}
			onterminal={v(() => c.capabilities.terminal) ? leave : undefined}
		/>
	{/if}
{/snippet}

<style>
	.slip-row {
		padding: 3px 0;
	}
	.mail-only {
		flex: 1;
		min-height: 0;
		overflow: auto;
		width: 100%;
		max-width: 776px;
		margin: 0 auto;
		padding: 10px 20px;
		box-sizing: border-box;
	}
	.behind {
		display: contents;
	}
	.project-chat {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-height: 0;
		min-width: 0;
		position: relative;
	}
	header,
	.choice {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 8px;
		padding: 4px 12px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		font-size: 12px;
	}
	.name {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-weight: 600;
	}
	.grow {
		flex: 1;
	}
	header :global(button) {
		flex: none;
	}
	.error {
		padding: 6px 10px;
		font-size: 12px;
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-semantic-error) 10%, transparent);
	}
</style>
