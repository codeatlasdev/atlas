/**
 * Owns: the project conversations of this window (one `Conversation` each, fed by one `host://event` listener), how a
 * tab moves between chat and terminal on the same session, and the engines' model lists.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import type { Anchor } from "#lib/chat/scroll.ts";
import type { Engine } from "#lib/chat/picker.ts";
import { wallTitle } from "#lib/chat/wall.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { saveDraft, type Draft } from "#lib/chat/draft.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import { api, errText } from "#lib/api.ts";
import { host, hostCall } from "#lib/host.ts";
import { hostEvents } from "#lib/hostEventsApp.ts";
import { isHostFailure } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
import { Conversation } from "./conversation.ts";
import { noticeTracker } from "./notices.ts";
import type { Words } from "./thread.ts";
import { createPictureCache } from "./pictureCache.ts";

const words: Words = {
	error: errText,
	offline: (e) => {
		if ((e as { code?: unknown } | null)?.code !== "hostd.unanswered") return isHostFailure(e);
		openWhenHostAnswers();
		return true;
	},
	turnFailed: (why, agent) => wallTitle(why, builtinAgent(agent)?.label ?? agent),
	trustFirst: () => m.chat_needs_trust(),
};

let awaiting = false;
/** A hostd that is silent keeps its connection: no reconnect follows, the shell says when it answers again. */
function openWhenHostAnswers() {
	if (awaiting) return;
	awaiting = true;
	void import("#lib/stores/hostSilent.ts").then(({ whenHostAnswers }) =>
		whenHostAnswers("local", () => {
			awaiting = false;
			// The window's own "host down" is only cleared by a reconnect, which a silent host does not make.
			void ws.syncPtys();
			held.forEach((l) => void l.conversation.open());
		}),
	);
}

export class Live {
	/** Moves with every change of the conversation: what a view reads it through. */
	version = $state(0);
	/** Where the person was reading, kept while the view is gone. */
	place: Anchor[] | undefined;
	readonly conversation: Conversation;
	constructor(id: string) {
		this.conversation = new Conversation(id, hostCall, words, () => {
			this.version++;
			this.#mark();
		});
	}

	#news = noticeTracker();
	/** A chat that finished, asks or needs a decision while unseen says so, as an agent terminal does. */
	#mark() {
		const c = this.conversation;
		const last = c.turns.at(-1);
		const answer = last?.turn?.items.findLast((i) => i.kind === "message");
		const tab = ws.doc.tabs.find((t) => t.conversation === c.id);
		if (tab?.kind === "chat") {
			const asks = c.asks.size > 0 || !!last?.input.trust;
			const state = asks ? "waiting" : c.running !== undefined ? "working" : last?.turn ? "done" : "idle";
			agents.chatState(tab, c.agent, state, answer?.kind === "message" ? answer.text : "");
		}
		const news = this.#news({
			synced: c.synced,
			running: c.running !== undefined,
			asks: [...c.asks.values()],
			trust: !!last?.input.trust,
			phase: last?.turn?.phase,
			said: last?.input.error?.title ?? (answer?.kind === "message" ? answer.text : ""),
		});
		if (tab) for (const n of news) agents.chatNotice(tab, c.agent, n.kind, n.said);
	}
}

const held = new Map<string, Live>();
let subscribed = false;
/** The pictures of every chat of the window, by `conversation:hash:size`. */
export const pictures = createPictureCache(64 * 1024 * 1024);

/** The tabs of other chats this window holds that wait for an answer, in tab order. */
function waitingTabs(except: string): Tab[] {
	return ws.doc.tabs.filter((t) => {
		const live = t.conversation && t.conversation !== except ? held.get(t.conversation) : undefined;
		// Reading `version` is what makes a view ask again when that chat changes.
		return !!live && live.version >= 0 && live.conversation.asks.size > 0;
	});
}

export const waitingElsewhere = (except: string): boolean => waitingTabs(except).length > 0;

/** Goes to the next chat that needs the person, after the one on screen. */
export function nextWaiting(from = ""): void {
	const tabs = ws.doc.tabs;
	const at = tabs.findIndex((t) => t.conversation === from);
	const waiting = waitingTabs(from);
	const next = waiting.find((t) => tabs.indexOf(t) > at) ?? waiting[0];
	if (next) showChat(next.worktreeId, next.agent ?? "", next.conversation!, next.groupId);
}

/** The last tab of a conversation is gone: the window holds nothing more of it. hostd keeps the record. */
export function releaseChat(id: string) {
	if (ws.doc.tabs.some((t) => t.conversation === id)) return;
	held.delete(id);
	pictures.release(`${id}:`);
}

function listening() {
	if (!subscribed) {
		subscribed = true;
		void listen<unknown>("host://event", (e) => {
			const push = e.payload as {
				ev?: string;
				conversation?: unknown;
				agent?: string;
				engine?: WireEngine;
				cwd?: string;
			};
			// An engine hostd was asked about has answered.
			if (push.ev === "chat_models" && push.agent && push.engine)
				return heard(push.agent, push.engine, push.cwd);
			const id = push.conversation;
			if (typeof id === "string") held.get(id)?.conversation.push(e.payload);
		});
		hostEvents.onReconnected(() => held.forEach((l) => void l.conversation.open()));
	}
}

export function liveChat(id: string): Live {
	listening();
	let live = held.get(id);
	if (!live) held.set(id, (live = new Live(id)));
	return live;
}

export type OpenAs = "chat" | "terminal";

/** Chat or terminal, per agent, as the person last chose. */
export async function openChoices(): Promise<Record<string, OpenAs>> {
	const { agentOpen } = await api.settings();
	return agentOpen && typeof agentOpen === "object" ? (agentOpen as Record<string, OpenAs>) : {};
}

export async function setOpenAs(agent: string, as: OpenAs): Promise<void> {
	try {
		await api.settingsPatch({ agentOpen: { ...(await openChoices()), [agent]: as } });
	} catch (e) {
		toast.error(errText(e));
	}
}

/**
 * An agent with a chat is being started. `null`: the terminal it is, by the person's choice in the settings. `ask`: the
 * person started it without saying which; that is a chat, which the header hands to a terminal at any moment. Started by
 * something else with no choice made, it stays a terminal.
 */
export async function asChat(
	worktreeId: string,
	agent: string,
	opts: {
		chat?: boolean;
		ask?: boolean;
		resume?: string;
		prompt?: string;
		groupId?: string;
		front?: boolean;
	},
): Promise<Tab | undefined | null> {
	if (!opts.chat) {
		const as = (await openChoices())[agent] ?? (opts.ask ? "chat" : "terminal");
		if (as !== "chat") return null;
	}
	return openChat(worktreeId, agent, {
		...(opts.resume ? { session: opts.resume } : {}),
		...(opts.prompt ? { prompt: opts.prompt } : {}),
		...(opts.groupId ? { groupId: opts.groupId } : {}),
		front: opts.front ?? true,
	});
}

/** Show a conversation as a tab of the worktree: the one that already shows it, else a new one. */
export function showChat(
	worktreeId: string,
	agent: string,
	conversation: string,
	groupId?: string,
	/** False: opened for somebody else, behind what the person looks at. */
	front = true,
): Tab {
	const shown = ws.doc.tabs.find((t) => t.conversation === conversation);
	if (front) ws.view = "worktree";
	if (shown) {
		if (front) ws.activate(shown.id);
		return shown;
	}
	return ws.openTab(
		worktreeId,
		{ kind: "chat", label: builtinAgent(agent)?.label ?? agent, agent, conversation },
		groupId,
		front,
	);
}

/** Show a conversation known by its id alone (a helper, or who started it), in the worktree it works in. */
export async function goChat(
	conversation: string,
	from: { worktreeId: string; groupId?: string },
): Promise<void> {
	try {
		const { agent, cwd } = await hostCall<{ agent: string; cwd: string }>("chat_open", {
			conversation,
			peek: true,
		});
		const at = ws.doc.worktrees.find((w) => !w.hostId && w.path === cwd)?.id ?? from.worktreeId;
		const same = ws.home(at) === ws.home(from.worktreeId);
		if (!same) ws.select(at);
		showChat(at, agent, conversation, same ? from.groupId : undefined);
	} catch (e) {
		ws.fail(e);
	}
}

/** The conversation of `agent` in the worktree: a new one, or the one of the engine session `session`. Why not is said. */
export async function chatOf(
	worktreeId: string,
	agent: string,
	{ session }: { session?: string | undefined } = {},
): Promise<string | undefined> {
	const w = ws.worktree(worktreeId);
	if (!w) return;
	try {
		const { conversation } = await hostCall<{ conversation: string }>("chat_open", {
			agent,
			cwd: w.path,
			...(session ? { session_id: session, peek: false } : {}),
		});
		return conversation;
	} catch (e) {
		ws.fail(e);
	}
}

/** Show that conversation, with a draft or a first message. */
export async function openChat(
	worktreeId: string,
	agent: string,
	opts: { session?: string; prompt?: string; groupId?: string; draft?: () => Draft; front?: boolean } = {},
): Promise<Tab | undefined> {
	const conversation = await chatOf(worktreeId, agent, { session: opts.session });
	if (!conversation) return;
	try {
		// Before the tab shows: its box reads the draft when it appears.
		if (opts.draft) saveDraft(conversation, opts.draft());
		const tab = showChat(worktreeId, agent, conversation, opts.groupId, opts.front);
		if (opts.prompt) {
			const c = liveChat(conversation).conversation;
			await c.open();
			await c.send(opts.prompt);
		}
		return tab;
	} catch (e) {
		ws.fail(e);
	}
}

const EXIT_WAIT_MS = 5_000;

/** End the tab's terminal and wait until hostd saw it go: one writer per session. */
async function endTerminal(tab: Tab) {
	const pty = tab.pty;
	if (!pty) return;
	const { promise: exited, resolve: done } = Promise.withResolvers<void>();
	const off = await listen<{ ev: string; pty?: string }>("host://event", (e) => {
		if (e.payload.ev === "pty_exit" && e.payload.pty === pty) done();
	});
	const gone = ws.exited[pty] !== undefined;
	const timer = setTimeout(() => done(), EXIT_WAIT_MS);
	ws.forgetPty(pty, tab.id);
	tab.pty = undefined;
	try {
		await host.ptyKill(pty);
		if (!gone) await exited;
	} finally {
		clearTimeout(timer);
		off();
	}
}

/** The same tab, the same session, in the other place: the chat. */
export async function toChat(tab: Tab): Promise<void> {
	// The terminal ends for the chat to take the session: its helpers and commands end with it.
	const { confirmLoss, lossesOf } = await import("#lib/shell/loses.ts");
	const losses = (await lossesOf([tab])).filter((l) => !l.known || l.helpers || l.commandCount);
	const ok = await confirmLoss(losses, {
		confirmLabel: m.shell_commands_close_tab(),
		after: m.shell_commands_loss_ends_now(),
	});
	if (!ok) return;
	const agent = tab.agent!;
	const status = agents.status[tab.id];
	const session = status?.session_id ?? undefined;
	// The session something was said in is the one to show; a terminal that said nothing yet keeps its conversation.
	const bySession = session && (status?.prompt || !tab.conversation);
	const w = ws.worktree(tab.worktreeId);
	if (!w) return;
	// Something was said and no one told us the session: a chat would start a second one.
	if (!tab.conversation && !session && status?.prompt) {
		toast.error(m.project_chat_no_session({ agent: tab.label }));
		return;
	}
	const argv = tab.argv;
	try {
		await endTerminal(tab);
		await invoke("agent_pane_exited", { pane: tab.id }).catch(() => {});
		const view = await hostCall<{ conversation: string }>(
			"chat_open",
			bySession
				? { agent, cwd: w.path, session_id: session, peek: false }
				: tab.conversation
					? { conversation: tab.conversation }
					: { agent, cwd: w.path },
		);
		tab.conversation = view.conversation;
		tab.kind = "chat";
		delete tab.typed;
		await liveChat(view.conversation).conversation.open(true);
		delete agents.status[tab.id];
	} catch (e) {
		ws.fail(e);
		// The terminal is gone and the chat did not take over: bring the terminal back.
		if (!tab.pty && argv) await ws.restart(tab.id);
	}
}

/** The same tab, the same session, in the other place: the terminal. */
export async function toTerminal(
	tab: Tab,
	running?: "stop" | "wait",
	cancelled: () => boolean = () => false,
): Promise<void> {
	const c = liveChat(tab.conversation!).conversation;
	try {
		const paused = c.paused;
		const release = await c.release(running);
		if (cancelled() || !ws.doc.tabs.includes(tab)) {
			// The person changed their mind while the turn ran: the chat takes its session back.
			await c.open(true);
			if (!paused && c.queue.length) await c.unpause();
			return;
		}
		const session = release.session_id;
		const cmd = await invoke<{ env: Record<string, string>; label: string }>("agent_command", {
			agent: c.agent,
			tabId: tab.id,
			worktreeId: tab.worktreeId,
			prompt: null,
			resume: session ?? null,
		});
		Object.assign(tab, {
			kind: "terminal",
			agent: c.agent,
			argv: release.argv,
			cwd: release.cwd,
			env: cmd.env,
			session,
			label: cmd.label,
		});
		await ws.restart(tab.id);
		void invoke("agent_bind", { pane: tab.id, agent: c.agent, cwd: release.cwd }).catch(() => {});
	} catch (e) {
		// The person cancelled the wait.
		if ((e as { code?: string }).code !== "chat.release_cancelled") toast.error(errText(e));
	}
}

interface WireEngine {
	status: "ok" | "loading" | "signed_out" | "failed" | "missing";
	models?: { id: string; label: string; resolved?: string; efforts?: string[]; roles?: string[] }[];
	efforts?: string[];
	version?: string;
	modes?: string[];
	/** What the person last chose for it. */
	mode?: string;
	/** What the engine's own settings say, for the folder that was asked about. */
	default?: { model?: string | null; effort?: string | null; mode?: string | null };
}

const EFFORTS: Record<string, () => string> = {
	minimal: () => m.project_chat_effort_minimal(),
	low: () => m.project_chat_effort_low(),
	medium: () => m.project_chat_effort_medium(),
	high: () => m.project_chat_effort_high(),
	xhigh: () => m.project_chat_effort_xhigh(),
	max: () => m.project_chat_effort_max(),
};

export function toEngines(wire: Record<string, WireEngine>): Engine[] {
	return Object.entries(wire).map(([id, e]) => ({
		id,
		name: builtinAgent(id)?.label ?? id,
		...(e.version ? { version: e.version } : {}),
		state: e.status === "ok" ? "ready" : e.status,
		...(e.modes?.length ? { modes: dedupeBy(e.modes, (x) => x) } : {}),
		...((e.mode ?? e.default?.mode) ? { mode: (e.mode ?? e.default?.mode)! } : {}),
		starts: {
			...(e.default?.model ? { model: e.default.model } : {}),
			...(e.default?.effort ? { effort: e.default.effort } : {}),
		},
		models: dedupeBy(e.models ?? [], (x) => x.id).map((x) => {
			const efforts = x.efforts?.length ? x.efforts : e.efforts;
			return {
				id: x.id,
				name: x.label,
				...(x.resolved ? { resolved: x.resolved } : {}),
				...(x.roles?.length ? { roles: x.roles } : {}),
				...(efforts?.length
					? {
							efforts: dedupeBy(efforts, (l) => l).map((level) => ({
								id: level,
								name: EFFORTS[level]?.() ?? level,
							})),
						}
					: {}),
			};
		}),
	}));
}

/**
 * The model lists as hostd last cached them; they show while a new answer is on its way. `at`: as the engines said them
 * for a folder, whose own settings may name other models.
 */
export const engines = $state<{ list: Engine[]; at: Record<string, Engine[]> }>({ list: [], at: {} });
/** The folder the engines are asked about; none for a worktree of another computer. */
export function folderOf(worktreeId: string): string | undefined {
	const w = ws.worktree(worktreeId);
	return w?.hostId ? undefined : w?.path;
}
export const enginesAt = (cwd: string | undefined): Engine[] => (cwd && engines.at[cwd]) || engines.list;

function put(list: Engine[], next: Engine) {
	const at = list.findIndex((e) => e.id === next.id);
	if (at < 0) list.push(next);
	else list[at] = next;
}
function heard(agent: string, engine: WireEngine, cwd?: string) {
	const next = toEngines({ [agent]: engine })[0]!;
	if (cwd) return void (engines.at[cwd] && put(engines.at[cwd], next));
	put(engines.list, next);
	// A folder that had no answer of its own shows this one.
	for (const list of Object.values(engines.at))
		if (list.find((e) => e.id === agent)?.state !== "ready") put(list, { ...next });
}

/** The first call listens for the answers that arrive later (`chat_models` pushes). */
export async function loadEngines(refresh = false, cwd?: string): Promise<void> {
	listening();
	const r = await hostCall<{ engines: Record<string, WireEngine> }>("chat_models", {
		refresh,
		...(cwd ? { cwd } : {}),
	}).catch(() => null);
	if (!r) return;
	const list = toEngines(r.engines);
	if (cwd) engines.at[cwd] = list;
	if (!cwd || !engines.list.length) engines.list = list;
	// A probe that failed, or a sign-in done since, is asked again rather than shown as it was.
	if (!refresh && Object.values(r.engines).some((e) => e.status === "failed" || e.status === "signed_out"))
		await loadEngines(true, cwd);
}
