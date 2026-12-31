import { invoke } from "@tauri-apps/api/core";
import { m } from "#lib/i18n/m.ts";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "@codeatlasdev/ui";
import { sound } from "#lib/sound/sound.svelte.ts";
import { agentSound } from "#lib/sound/triggers.ts";
import { api, errText } from "#lib/api.ts";
import { host } from "#lib/host.ts";
import { titleState } from "#lib/title.ts";
import { noticeText, shouldNotify, type TermNotice } from "#lib/termNotice.ts";
import type { PressureEvent, PressureSettings } from "#lib/panel/pressure.ts";
import { PressureNotice } from "#lib/panel/pressureNotice.ts";
import { mail } from "#lib/mail/mail.svelte.ts";
import type { AgentMail } from "#lib/mail/types.ts";
import { uid, ws, type Tab } from "#lib/stores/workspace.svelte.ts";
import { agentPlace } from "#lib/stores/agentWhere.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { activityTracker } from "#lib/stores/agentActivity.ts";
import type { AgentIntegration } from "#lib/stores/agentIntegration.ts";

interface AgentInfo {
	id: string;
	label: string;
	installed: boolean;
	path: string | null;
	version: string | null;
	/** A user-defined agent (Settings → Agents → Custom agents), any CLI. */
	custom: boolean;
	/** It has a chat beside its terminal. */
	chat?: boolean;
}

export type AgentState = "idle" | "working" | "blocked" | "waiting" | "done";

interface AgentStatus {
	state: AgentState;
	agent: string;
	session_id: string | null;
	session_file: string | null;
	model: string | null;
	prompt: string | null;
	last_message: string | null;
	updated_at: number;
	state_started_at: number;
	worktree_id: string | null;
	tab_id: string | null;
	/** The git checkout the agent last changed something in (hostd). */
	work_dir?: string | null;
	work_branch?: string | null;
	/** The session's own title. */
	title?: string | null;
	/** The agent left the terminal: its session ended or its program exited. */
	ended?: boolean;
}

interface Inbox {
	id: string;
	ts: number;
	worktreeId: string;
	tabId: string;
	title: string;
	/** An agent's notice: the words are picked when shown, in the language of then. */
	state?: "done" | "needs_you";
	/** The agent's or terminal's own words; empty when `state` says it all. */
	body: string;
	read: boolean;
	/** A chat's question or decision: what the body says in place of the last words. */
	ask?: "asks" | "decision";
	/** An agent's answer to the person: it opens the messages, not a tab. */
	mail?: { id: string; from: string };
}

/** The answers the person was already told of, so each is told once, across restarts. */
const NOTICED = "atlas.mail.noticed";
const NOTICED_MAX = 200;

/** Hooks are authoritative; the title fallback only applies after this much hook silence. */
const HOOK_GRACE_MS = 5_000;
const INBOX_MAX = 50;
const ATTENTION: Record<string, true> = {
	done: true,
	waiting: true,
	blocked: true,
};

class Agents {
	list = $state<AgentInfo[]>([]);
	defaultAgent = $state("omp");
	/** Live status per pane key (= terminal tab id). */
	status = $state<Record<string, AgentStatus>>({});
	inbox = $state<Inbox[]>([]);
	notify = $state<PressureSettings>({
		enabled: true,
		sound: true,
		suppressWhenFocused: true,
		pressure: true,
	});
	private pressure = new PressureNotice();
	/** Installed agents and whether their hooks are on (hostd `agent_integrations`). */
	integrations = $state<AgentIntegration[]>([]);
	private focused = true;
	private off: UnlistenFn[] = [];
	/** Working/idle from terminal output, for custom agents (no hooks unless they call `atlas hook`). */
	private activity = activityTracker((pane, state) => {
		const tab = ws.tab(pane);
		if (tab) this.fallback(tab, state);
	});

	async init() {
		const s = await api.settings();
		if (typeof s.defaultAgent === "string") this.defaultAgent = s.defaultAgent;
		if (s.notifications && typeof s.notifications === "object")
			this.notify = {
				...this.notify,
				...(s.notifications as Partial<PressureSettings>),
			};
		const win = getCurrentWindow();
		this.focused = await win.isFocused();
		// What arrived while the app was closed is told too, so the list is read now and not when a page wants it.
		mail.onAnswer((x) => this.mailNotice(x));
		void mail.load();
		this.off.push(
			await win.onFocusChanged(({ payload }) => {
				this.focused = payload;
				const w = ws.selected;
				if (payload && w?.unread) w.unread = false;
			}),
			await listen<{ pane_key: string; status: AgentStatus }>("agent://status", (e) =>
				this.apply(e.payload.pane_key, e.payload.status),
			),
			await listen<{ tab: string } & TermNotice>("term://notify", (e) => this.termNotice(e.payload)),
			await listen<{ ev: string; pty?: string; title?: string }>("host://event", (e) => {
				if (e.payload.ev === "machine_pressure")
					return this.pressure.handle(e.payload as PressureEvent, this.notify, this.focused);
				const tab = e.payload.pty ? ws.doc.tabs.find((t) => t.pty === e.payload.pty && t.agent) : undefined;
				if (!tab) return;
				if (e.payload.ev === "pty_exit") {
					this.activity.forget(tab.id);
					void invoke("agent_pane_exited", { pane: tab.id });
				}
				if (e.payload.ev === "pty_title") {
					const state = titleState(e.payload.title ?? "");
					const cur = this.status[tab.id];
					if (state) this.fallback(tab, state);
					// "Working" that only a spinning title said ends with the spinner (Codex loading a resumed session).
					else if (cur?.updated_at === 0 && cur.state === "working") this.fallback(tab, "idle");
				}
				if (e.payload.ev === "pty_activity" && this.list.find((a) => a.id === tab.agent)?.custom)
					this.activity.bump(tab.id);
			}),
			await listen<{ host: string }>("host://reconnected", async () => {
				const fresh = await invoke<Record<string, AgentStatus>>("agent_status_all").catch(() => null);
				if (fresh) this.status = { ...this.status, ...fresh };
				for (const t of ws.doc.tabs) if (fresh?.[t.id]) this.own(t, fresh[t.id]!);
			}),
		);
		this.status = await invoke<Record<string, AgentStatus>>("agent_status_all");
		// Restart recovery: panes the hub doesn't know get their state from the title.
		for (const t of ws.doc.tabs) {
			const known = this.status[t.id];
			if (known) this.own(t, known);
			else if (t.agent && t.pty) {
				const state = titleState(ws.titles[t.pty] ?? "");
				if (state) this.fallback(t, state);
				else if (t.typed) this.leave(t);
			}
		}
		this.list = await invoke<AgentInfo[]>("agent_list");
		void this.checkIntegrations();
	}

	dispose() {
		this.off.forEach((u) => u());
		this.off = [];
	}

	/** A terminal somebody typed an agent into is that agent's tab while it runs: every list of agents then has it. */
	private own(tab: Tab, st: AgentStatus) {
		if (tab.kind !== "terminal" || tab.watch || (tab.agent && !tab.typed)) return;
		if (st.ended) return this.leave(tab);
		tab.agent = st.agent;
		tab.typed = true;
	}

	/** The agent somebody typed is gone: a plain terminal again. */
	private leave(tab: Tab) {
		if (!tab.typed) return;
		delete tab.agent;
		delete tab.typed;
	}

	/** State from the terminal (title, output) when the agent's hooks have been silent for `HOOK_GRACE_MS`. */
	private fallback(tab: Tab, state: AgentState) {
		const cur = this.status[tab.id];
		if (cur && Date.now() - cur.updated_at < HOOK_GRACE_MS) return;
		if (cur?.state === state) return;
		// `π > task` only says "not working": it does not turn a finished or waiting agent into an idle one.
		if (state === "idle" && (cur?.state === "done" || cur?.state === "waiting")) return;
		this.apply(
			tab.id,
			{
				...(cur ?? {
					agent: tab.agent!,
					session_id: null,
					session_file: null,
					model: null,
					prompt: null,
					last_message: null,
					worktree_id: tab.worktreeId,
					tab_id: tab.id,
				}),
				state,
				state_started_at: Date.now(),
				updated_at: 0,
			},
			true,
		);
	}

	/** An agent answered the person: the bell and the banner, once; the entry is read when the message is. */
	mailNotice(x: AgentMail) {
		if (x.state === "read") {
			const entry = this.inbox.find((n) => n.mail?.id === x.id);
			if (entry) entry.read = true;
			return;
		}
		if (x.state !== "waiting" && x.state !== "delivered") return;
		const told: string[] = JSON.parse(localStorage.getItem(NOTICED) ?? "[]");
		if (told.includes(x.id)) return;
		localStorage.setItem(NOTICED, JSON.stringify([...told, x.id].slice(-NOTICED_MAX)));
		const entry = {
			id: uid(),
			ts: Date.now(),
			worktreeId: "",
			tabId: "",
			title: "",
			mail: { id: x.id, from: x.from },
			body: x.text.replace(/\s+/g, " ").trim().slice(0, 120),
			read: false,
		};
		this.inbox = [entry, ...this.inbox].slice(0, INBOX_MAX);
		const tabVisible = ws.view === "agents" && mail.page === "messages";
		if (shouldNotify(this.notify, { windowFocused: this.focused, tabVisible }))
			void invoke("agent_notify", {
				title: m.mail_notice_title({ agent: x.from }),
				body: entry.body,
				sound: this.notify.sound,
			}).catch(() => {});
	}

	/** OSC 9 / 777 from a terminal: inbox entry, unread dot and (when away) a system banner, like an agent finishing. */
	private termNotice(e: { tab: string } & TermNotice) {
		const tab = ws.tab(e.tab);
		if (!tab) return;
		const w = ws.worktree(tab.worktreeId);
		const tabVisible = ws.onScreen(tab);
		const away = !this.focused || !tabVisible;
		if (w && away) w.unread = true;
		const { title, body } = noticeText(e, w?.name);
		this.inbox = [
			{
				id: uid(),
				ts: Date.now(),
				worktreeId: tab.worktreeId,
				tabId: tab.id,
				title,
				body,
				read: false,
			},
			...this.inbox,
		].slice(0, INBOX_MAX);
		if (shouldNotify(this.notify, { windowFocused: this.focused, tabVisible }))
			void invoke("agent_notify", {
				title,
				body,
				sound: this.notify.sound,
			}).catch(() => {});
	}

	/** Which worktree the agent of this tab works in now (#1439). */
	place(tab: Tab) {
		return agentPlace(tab, this.status[tab.id]?.work_dir, ws.doc.worktrees);
	}

	/**
	 * Set when Atlas cannot know where this agent works: nothing was heard from it and it has no hooks (integration
	 * off, or a custom agent), so the tab's worktree is only where it was opened (#1439). `enable` when there is an
	 * integration to turn on.
	 */
	silent(tab: Tab): { label: string; enable?: string } | undefined {
		if (this.status[tab.id]?.work_dir || ws.worktree(tab.worktreeId)?.hostId) return;
		const off = this.integrations.find((a) => a.id === tab.agent && a.state === "missing");
		if (off) return { label: off.label, enable: off.id };
		const custom = this.list.find((a) => a.id === tab.agent && a.custom);
		if (custom) return { label: custom.label };
	}

	/** An agent went into a checkout the sidebar does not have: it may be a worktree it just made. */
	private discover(pane: string) {
		const tab = ws.tab(pane);
		const repo = tab && ws.worktree(tab.worktreeId)?.repoId;
		if (!repo || this.place(tab).folder === undefined) return;
		void api.worktreesImport(repo).then(
			(n) => (n ? store.refresh() : undefined),
			() => {},
		);
	}

	private apply(pane: string, st: AgentStatus, fromTitle = false) {
		const prev = this.status[pane]?.state;
		const dir = this.status[pane]?.work_dir;
		this.status[pane] = st;
		if (st.work_dir !== dir) this.discover(pane);
		const tab = ws.tab(pane);
		if (tab) this.own(tab, st);
		// Only a session with a conversation in it can be resumed.
		const session = st.agent === "omp" ? st.session_file : st.session_id;
		if (tab && session && (st.prompt || st.last_message)) tab.session = session;
		const worktreeId = tab?.worktreeId ?? st.worktree_id;
		if (!worktreeId || prev === st.state) return;
		// The history says where the work was done; unread and notifications stay with the tab that is opened to see it.
		ws.pushFeed({
			ts: Date.now(),
			worktreeId: (tab && this.place(tab).worktreeId) || worktreeId,
			tabId: pane,
			agent: st.agent,
			state: st.state,
			text: st.last_message ?? undefined,
			session: st.session_id ?? undefined,
		});
		const w = ws.worktree(worktreeId);
		if (w) w.lastActivityAt = Date.now();
		if (fromTitle || prev !== "working" || !ATTENTION[st.state]) return;
		const away = !this.focused || !(tab ? ws.onScreen(tab) : ws.doc.selected === worktreeId);
		if (w && away) w.unread = true;
		const cue = agentSound(st.state);
		if (cue) sound.play(cue);
		const title = `${w?.name ?? "worktree"} · ${st.agent}`;
		const state = st.state === "done" ? ("done" as const) : ("needs_you" as const);
		const said = state === "done" ? (st.last_message ?? "").replace(/\s+/g, " ").slice(0, 120) : "";
		const entry = {
			id: uid(),
			ts: Date.now(),
			worktreeId,
			tabId: pane,
			title,
			state,
			body: said,
			read: false,
		};
		const body = this.inboxBody(entry);
		this.inbox = [entry, ...this.inbox].slice(0, INBOX_MAX);
		if (this.notify.enabled && (away || !this.notify.suppressWhenFocused))
			void invoke("agent_notify", {
				title,
				body,
				sound: this.notify.sound,
			}).catch(() => {});
	}

	/** What a project chat is doing, where every list reads the state of an agent. */
	chatState(tab: Tab, agent: string, state: AgentState, said: string) {
		const cur = this.status[tab.id];
		// A chat that writes says so with every word.
		if (cur?.state === state && (state === "working" || (cur.last_message ?? "") === said)) return;
		this.status[tab.id] = {
			state,
			agent,
			session_id: null,
			session_file: null,
			model: null,
			prompt: null,
			last_message: said || (cur?.last_message ?? null),
			updated_at: 0,
			state_started_at: cur?.state === state ? cur.state_started_at : Date.now(),
			worktree_id: tab.worktreeId,
			tab_id: tab.id,
		};
	}

	/** A project chat's news, to a person who is not looking at it: the inbox, the dot and the banner of a terminal agent. */
	chatNotice(tab: Tab, agent: string, kind: "finished" | "asks" | "decision", said: string) {
		const w = ws.worktree(tab.worktreeId);
		if (!w) return;
		const visible = ws.onScreen(tab);
		if (this.focused && visible) return;
		w.unread = true;
		const state = kind === "finished" ? ("done" as const) : ("needs_you" as const);
		const cue = agentSound(kind === "finished" ? "done" : "blocked");
		if (cue) sound.play(cue);
		const entry = {
			id: uid(),
			ts: Date.now(),
			worktreeId: w.id,
			tabId: tab.id,
			title: `${w.name} · ${agent}`,
			state,
			...(kind === "finished" ? {} : { ask: kind }),
			body: said.replace(/\s+/g, " ").trim().slice(0, 120),
			read: false,
		};
		this.inbox = [entry, ...this.inbox].slice(0, INBOX_MAX);
		if (
			shouldNotify(this.notify, {
				windowFocused: this.focused,
				tabVisible: visible,
			})
		)
			void invoke("agent_notify", {
				title: entry.title,
				body: this.inboxBody(entry),
				sound: this.notify.sound,
			}).catch(() => {});
	}

	inboxBody(n: Pick<Inbox, "state" | "body" | "ask">): string {
		if (n.ask === "asks") return m.chat_finish_asks();
		if (n.ask === "decision") return m.chat_finish_decide();
		if (n.state === "needs_you") return m.crew_chat_header_needs_you();
		return n.body || (n.state === "done" ? m.crew_chat_task_reply_done() : "");
	}

	/** Re-read the agent list (after custom agents change in Settings). */
	async refresh() {
		this.list = await invoke<AgentInfo[]>("agent_list");
	}

	async setDefault(id: string) {
		this.defaultAgent = id;
		await api.settingsPatch({ defaultAgent: id });
	}

	async saveNotify() {
		await api.settingsPatch({ notifications: this.notify });
	}

	/** The agent a new one starts with: the person's default, else the first one installed. `chat`: of those with a chat. */
	first(chat = false): AgentInfo | undefined {
		const able = this.list.filter((a) => a.installed && (!chat || a.chat));
		return able.find((a) => a.id === this.defaultAgent) ?? able[0];
	}

	/**
	 * Open an agent in the worktree (focused group unless `groupId`): its chat or its terminal, as `chat` says, else
	 * as the person chose. A crew server's worktree has no chat here.
	 */
	async launch(
		worktreeId: string,
		agent = this.defaultAgent,
		opts: {
			prompt?: string;
			resume?: string;
			groupId?: string;
			chat?: boolean;
			ask?: boolean;
			/** False: its tab waits behind the one in front. */
			front?: boolean;
		} = {},
	) {
		if (
			opts.chat !== false &&
			this.list.some((a) => a.id === agent && a.chat) &&
			!ws.worktree(worktreeId)?.hostId
		) {
			const { asChat } = await import("#lib/projectChat/chats.svelte.ts");
			const tab = await asChat(worktreeId, agent, opts);
			if (tab !== null) return tab;
		}
		const tabId = uid();
		try {
			const cmd = await invoke<{
				argv: string[];
				env: Record<string, string>;
				label: string;
			}>("agent_command", {
				agent,
				tabId,
				worktreeId,
				prompt: opts.prompt ?? null,
				resume: opts.resume ?? null,
			});
			const t = await ws.newTerminal(worktreeId, {
				tabId,
				argv: cmd.argv,
				env: cmd.env,
				label: cmd.label,
				agent,
				groupId: opts.groupId,
				front: opts.front,
			});
			// Hooks that arrive without this tab's env (Codex) are matched by agent + cwd.
			const w = ws.worktree(worktreeId);
			if (t && w) void invoke("agent_bind", { pane: t.id, agent, cwd: w.path }).catch(() => {});
			if (t)
				this.status[t.id] = {
					state: "idle",
					agent,
					session_id: null,
					session_file: opts.resume ?? null,
					model: null,
					prompt: opts.prompt ?? null,
					last_message: null,
					updated_at: 0,
					state_started_at: Date.now(),
					worktree_id: worktreeId,
					tab_id: t.id,
				};
			return t;
		} catch (e) {
			toast.error(errText(e));
		}
	}

	/**
	 * Submit text to an agent terminal as a bracketed paste (keeps newlines, no `@`/`/` autocomplete popups), then
	 * Enter once the TUI has taken the paste. The framing and the pause live in Rust (`agent/send.rs`), the one
	 * implementation the dock shares.
	 */
	async send(tabId: string, text: string) {
		const t = ws.tab(tabId);
		if (!t?.pty) return false;
		await invoke("agent_send", { pty: t.pty, text });
		return true;
	}

	/** Agent tabs of a worktree, most recently active first. */
	tabsIn(worktreeId: string): Tab[] {
		const recent = ws.mru(worktreeId);
		return ws
			.tabsOf(worktreeId)
			.filter((t) => t.agent && t.pty)
			.sort((a, b) => (recent.indexOf(a.id) + 1 || 99) - (recent.indexOf(b.id) + 1 || 99));
	}

	/** Ask hostd which installed agents have their hooks on. */
	async checkIntegrations() {
		const r = await invoke<{ agents: AgentIntegration[] }>("agent_integrations").catch(() => null);
		if (r) this.integrations = r.agents;
	}

	/** Turn an agent's hooks on (`atlas setup <agent> --apply`), then check again. */
	async enableIntegration(id: string) {
		const a = this.integrations.find((a) => a.id === id);
		if (!a) return;
		const r = await host
			.exec("/", ["atlas", "setup", a.setup, "--apply"], {
				timeout_ms: 120_000,
			})
			.catch((e) => {
				toast.error(errText(e));
				return null;
			});
		if (r && r.code !== 0) toast.error(r.stderr || `atlas setup ${a.setup} failed`);
		await this.checkIntegrations();
		if (this.integrations.find((x) => x.id === id)?.state === "ok")
			toast.success(`${a.label} integration enabled`);
	}
}

export const agents = new Agents();
