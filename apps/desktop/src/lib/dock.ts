/**
 * The agent dock (`/dock`): a bar on a screen edge with one face per agent. Like the tray popover it is a second
 * webview with no workspace of its own: the main window publishes the agents it knows (`buildSnapshot`) and Rust
 * caches them.
 *
 * Everything here is pure (no Svelte, no IPC): the snapshot producer, what the bar lists and in which order, and which
 * agents started to wait. `dock.test.ts` pins them; the snapshot's JSON shape is also read by Rust
 * (`__fixtures__/dock-snapshot.json`, `dock.rs`).
 */
import type { TrayIcon } from "#lib/tray.ts";

export type DockKind = "chat" | "terminal" | "crewmate";
export type DockAgentState = "idle" | "working" | "waiting" | "done";

/** What the main window publishes for each agent (camelCase: Rust deserializes the same keys). */
export interface DockAgent {
	/** Stable across publishes; what pins, mutes and the open popover name. */
	key: string;
	kind: DockKind;
	name: string;
	/** `omp`, `claude`, `codex` or a custom agent id: its logo. */
	agent: string;
	/** Project of a chat or terminal; the server of a crewmate. */
	project: string;
	state: DockAgentState;
	/** What it waits for, where that is known. */
	asks: "approval" | "question" | null;
	/** It ended or spoke while nobody looked. */
	unseen: boolean;
	lastMessage: string | null;
	/** Milliseconds. */
	updatedAt: number;
	/** A chat or terminal: its tab in the main window. */
	tabId?: string;
	/** A terminal: where its text goes. */
	pty?: string;
	/** A chat: hostd's conversation, and the folder it works in. */
	conversation?: string;
	worktreeId?: string;
	cwd?: string;
	/** A crewmate. */
	hostKey?: string;
	crewmateId?: string;
	/** A crewmate's face, or the one given to a chat. Unvalidated wire value (`normalizeLook`). */
	look?: unknown;
}

/** A project a new chat can start in. */
export interface DockProject {
	id: string;
	name: string;
	path: string;
	/** Its tile, as the tray draws it. */
	icon?: TrayIcon;
	hue?: number;
}

/** The theme the main window applies, so the dock follows a change without being built again. */
export interface DockTheme {
	name: string;
	dark: boolean;
	scheme: "dark" | "light" | "system";
	vars: Record<string, string>;
}

export interface DockSnapshot {
	theme?: DockTheme;
	at: number;
	agents: DockAgent[];
	projects: DockProject[];
	/** The engine a new chat starts with; `null` when none installed has a chat. */
	engine: string | null;
}

export const EMPTY_DOCK_SNAPSHOT: DockSnapshot = { at: 0, agents: [], projects: [], engine: null };

export type DockEdge = "right" | "left" | "bottom";
export type DockSize = "small" | "medium" | "large";

/** The dock settings as Rust serializes them (`dock::DockPrefs`, camelCase). */
export interface DockPrefs {
	enabled: boolean;
	/** Summon key in the keymap's stroke grammar (`ctrl-alt-space`), `""` = none. */
	summon: string;
	/** Hide / show key, `""` = none. Stays registered while the bar is hidden: it is the way back. */
	toggle: string;
	edge: DockEdge;
	/** Where the bar's middle is along its edge, 0 to 1. */
	at: number;
	size: DockSize;
	autoHide: boolean;
	listChats: boolean;
	listCrewmates: boolean;
	pinned: string[];
	muted: string[];
}

export const DEFAULT_DOCK_PREFS: DockPrefs = {
	enabled: true,
	summon: "ctrl-alt-space",
	toggle: "ctrl-alt-d",
	edge: "right",
	at: 0.5,
	size: "medium",
	autoHide: false,
	listChats: true,
	listCrewmates: true,
	pinned: [],
	muted: [],
};

/** Face diameter in logical px. */
export const FACE_PX: Record<DockSize, number> = { small: 30, medium: 38, large: 48 };

/** Tab shape `buildSnapshot` needs (a subset of the workspace `Tab`). */
export interface TabLike {
	id: string;
	worktreeId: string;
	kind?: string;
	label?: string;
	agent?: string;
	pty?: string;
	conversation?: string;
}

interface StatusLike {
	state: "idle" | "working" | "blocked" | "waiting" | "done";
	last_message: string | null;
	updated_at: number;
	state_started_at?: number;
}

/** A chat's row of hostd's `agents_overview` (`chat/overview.rs`). It knows chats this window never opened. */
export interface ChatRow {
	conversation: string;
	title?: string | null;
	state?: string;
	needs?: string | null;
	last?: string | null;
	since_ms?: number;
	look?: unknown;
	profile?: { name?: string };
}

export interface CrewLike {
	hostKey: string;
	hostName: string;
	unseen?: boolean;
	crewmate: {
		id: string;
		name: string;
		agent: string;
		state: string;
		look?: unknown;
		last?: { text: string; ts: number; finished_at?: number };
		pending_approval?: unknown;
		waiting_task?: unknown;
	};
}

const millis = (t: number) => (t > 0 && t < 1e12 ? t * 1000 : t);

function crewAgent({ hostKey, hostName, unseen, crewmate: c }: CrewLike): DockAgent {
	const state =
		c.state === "needs_you" ? "waiting" : c.state === "working" ? "working" : unseen ? "done" : "idle";
	return {
		key: `crew:${hostKey}/${c.id}`,
		kind: "crewmate",
		name: c.name,
		agent: c.agent,
		project: hostName,
		state,
		asks: state !== "waiting" ? null : c.pending_approval ? "approval" : "question",
		unseen: unseen ?? false,
		lastMessage: c.last?.text ?? null,
		updatedAt: millis(c.last?.finished_at ?? c.last?.ts ?? 0),
		hostKey,
		crewmateId: c.id,
		...(c.look ? { look: c.look } : {}),
	};
}

/**
 * The agents of the app: every project chat, every agent terminal with a pty, and every crewmate. A plain terminal is
 * not an agent.
 */
export function buildSnapshot(input: {
	now: number;
	tabs: readonly TabLike[];
	worktree: (id: string) => { name: string; project: string; path?: string } | undefined;
	status: (tabId: string) => Partial<StatusLike> | undefined;
	unseen?: (tabId: string) => boolean;
	chats?: ReadonlyMap<string, ChatRow>;
	crew?: readonly CrewLike[];
	projects: readonly DockProject[];
	engine: string | null;
}): DockSnapshot {
	const agents: DockAgent[] = [];
	const seen = new Set<string>();
	for (const t of input.tabs) {
		const chat = t.kind === "chat" && !!t.conversation;
		if (!t.agent || (!chat && !t.pty)) continue;
		const key = chat ? `chat:${t.conversation}` : `term:${t.id}`;
		// The same conversation in two tabs is one agent.
		if (seen.has(key)) continue;
		seen.add(key);
		const w = input.worktree(t.worktreeId);
		const s = input.status(t.id);
		const row = chat ? input.chats?.get(t.conversation!) : undefined;
		// hostd's word wins while it says something runs or waits: a chat this window never opened has no other.
		const live = row?.state && row.state !== "idle" ? row.state : s?.state;
		// "blocked" is a call that waits for leave, "waiting" a question.
		const state =
			live === "waiting" || live === "blocked"
				? "waiting"
				: live === "working" || live === "done"
					? live
					: "idle";
		const project = w?.project || w?.name || "";
		agents.push({
			key,
			kind: chat ? "chat" : "terminal",
			name: (chat && (row?.profile?.name || row?.title || t.label)) || project || t.agent,
			agent: t.agent,
			project,
			state,
			asks:
				state !== "waiting"
					? null
					: row?.needs === "approval" || (!row?.needs && live === "blocked")
						? "approval"
						: "question",
			unseen: input.unseen?.(t.id) ?? false,
			lastMessage: s?.last_message ?? row?.last ?? null,
			updatedAt: millis(Math.max(row?.since_ms ?? 0, s?.updated_at || s?.state_started_at || 0)),
			tabId: t.id,
			...(chat
				? {
						conversation: t.conversation!,
						worktreeId: t.worktreeId,
						...(w?.path ? { cwd: w.path } : {}),
						...(row?.look ? { look: row.look } : {}),
					}
				: { pty: t.pty! }),
		});
	}
	agents.push(...(input.crew ?? []).map(crewAgent));
	return { at: input.now, agents, projects: [...input.projects], engine: input.engine };
}

/** Faces in the bar before the rest go behind one "+N". */
export const MAX_FACES = 8;

const rank = (a: DockAgent, pinned: readonly string[]) =>
	pinned.includes(a.key) ? 0 : a.state === "waiting" ? 1 : a.state === "working" ? 2 : 3;

/** What the bar lists, in order: pinned first, then waits for you, working, most recent. */
export function listed(agents: readonly DockAgent[], prefs: DockPrefs): DockAgent[] {
	return agents
		.filter((a) => (a.kind === "crewmate" ? prefs.listCrewmates : prefs.listChats))
		.sort((a, b) => rank(a, prefs.pinned) - rank(b, prefs.pinned) || b.updatedAt - a.updatedAt);
}

/** The faces drawn, and those behind the "+N". */
export function split(agents: readonly DockAgent[]): { faces: DockAgent[]; rest: DockAgent[] } {
	return { faces: agents.slice(0, MAX_FACES), rest: agents.slice(MAX_FACES) };
}

/** The agents that started to wait since `before` (their keys), except those the person muted. */
export function startedWaiting(
	before: ReadonlySet<string>,
	agents: readonly DockAgent[],
	muted: readonly string[],
): DockAgent[] {
	return agents.filter((a) => a.state === "waiting" && !before.has(a.key) && !muted.includes(a.key));
}

export const waitingKeys = (agents: readonly DockAgent[]) =>
	new Set(agents.filter((a) => a.state === "waiting").map((a) => a.key));

/** A file attached to a message: a capture. */
export interface DockAttachment {
	path: string;
	kind: "screenshot" | "recording" | "gif" | "text";
}

/**
 * The message with the attached files after it. Agents read an image or a clip by path (`@/abs/path` in omp and
 * Claude Code), one per line so the instruction comes first; a path with spaces is quoted so it stays one token.
 */
export function withPaths(text: string, files: readonly DockAttachment[]): string {
	const refs = files.map((f) => (/\s/.test(f.path) ? `@"${f.path}"` : `@${f.path}`));
	return [text.trim(), ...refs].filter((p) => p !== "").join("\n");
}
