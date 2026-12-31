/**
 * The agents that are open now, once each, whatever started them (Atlas, a chat, a person who typed `omp` in a
 * terminal). The sidebar, the Agents page and its board all read this: two lists of agents never disagree.
 */
import { agents, type AgentState } from "./agents.svelte.ts";
import { store } from "./projects.svelte.ts";
import { tabLabel } from "./tabLabel.ts";
import type { FeedEntry } from "./workspaceTypes.ts";
import { ws, type Tab } from "./workspace.svelte.ts";

/** A conversation or a terminal that is open; `agent` and `state` are null for a plain terminal. */
export interface OpenRow extends Pick<OpenAgent, "tab" | "name" | "at" | "repoId" | "branch" | "since"> {
	agent: string | null;
	state: AgentState | null;
}

export interface OpenAgent {
	tab: Tab;
	agent: string;
	state: AgentState;
	/** The person's name for the tab, else the session's title, the terminal's, what it was asked, or the agent's. */
	name: string;
	/** The worktree it works in: not always the one its tab is in (#1439). */
	at: string;
	repoId: string;
	/** Atlas cannot know where it works: `at` is only where it was opened. */
	unsure: boolean;
	branch: string | null;
	/** Since when it is in this state. */
	since: number;
	/** Its last words, or what it was asked, in one line without marks. */
	said: string;
}

/** What an agent writes in the terminal's title before the name of its session: its sign, a spinner, an icon. */
const SIGNS = /^(?:[\s:!>\u03c0\u2733\u2800-\u28ff\ue000-\uf8ff]|[\u{f0000}-\u{10ffff}])+/u;

/** The session's name in a terminal title. */
export const sessionName = (title: string): string => title.replace(SIGNS, "").trim();

/**
 * Whether a title is only the folder the program runs in, as omp writes it before a session has a name (`/p/t/shop`),
 * alone or after the command, as fish does (`omp /p/t/shop`).
 */
export function onlyFolder(title: string, path: string): boolean {
	const last = (p: string) => p.split(/[\\/]/).filter(Boolean).at(-1);
	return /^(?:[\w.-]+ )?(?:~|[\\/]|[A-Za-z]:[\\/])/.test(title) && last(title) === last(path);
}

/** Markdown as one plain line: a list has no room for its marks. */
export const plain = (text: string): string =>
	text
		.replace(/```[^\n]*|[`*]+/g, "")
		.replace(/^\s*(?:#+|>|-)\s+/gm, "")
		.replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
		.replace(/\s+/g, " ")
		.trim()
		.slice(0, 200);

export function openAgents(): OpenAgent[] {
	return ws.doc.tabs.flatMap((tab): OpenAgent[] => {
		if (!tab.agent || !(tab.pty || tab.kind === "chat")) return [];
		const st = agents.status[tab.id];
		const at = agents.place(tab).worktreeId ?? tab.worktreeId;
		const w = ws.worktree(at);
		if (!w) return [];
		const own = sessionName((tab.pty && ws.titles[tab.pty]) || "");
		const folder = [w, ws.worktree(tab.worktreeId)].some((at) => at && onlyFolder(own, at.path));
		const title =
			st?.title || (folder || own === tab.agent ? "" : own) || plain(st?.prompt || "").slice(0, 60);
		return [
			{
				tab,
				agent: tab.agent,
				state: st?.state ?? "idle",
				// A terminal somebody typed an agent into is called "Terminal": that is not the agent's name.
				name: tabLabel(tab.typed ? { ...tab, label: tab.customLabel ? tab.label : tab.agent } : tab, title),
				at,
				repoId: w.repoId,
				unsure: tab.kind !== "chat" && !!agents.silent(tab),
				branch: st?.work_branch || w.branch || null,
				since: st?.state_started_at || tab.createdAt,
				said: plain(st?.last_message || st?.prompt || ""),
			},
		];
	});
}

/** Every agent and every plain terminal, once each. A watched crewmate's terminal is the crewmate's, not one of these. */
export function openWork(open: OpenAgent[] = openAgents()): OpenRow[] {
	const plain = ws.doc.tabs.flatMap((tab): OpenRow[] => {
		if (tab.agent || tab.watch || tab.kind !== "terminal") return [];
		const w = ws.worktree(tab.worktreeId);
		if (!w) return [];
		const own = sessionName((tab.pty && ws.titles[tab.pty]) || "");
		return [
			{
				tab,
				agent: null,
				state: null,
				name: tabLabel(tab, onlyFolder(own, w.path) ? "" : own),
				at: w.id,
				repoId: w.repoId,
				branch: w.branch || null,
				since: tab.createdAt,
			},
		];
	});
	return [...open, ...plain];
}

/**
 * What is over: each session of the history that no open agent continues, once, with the last thing heard of it. A
 * session taken up in another tab is the same one.
 */
export function pastSessions(feed: FeedEntry[], open: OpenAgent[]): FeedEntry[] {
	const seen = new Set<string>();
	for (const a of open) {
		seen.add(a.tab.id);
		const session = agents.status[a.tab.id]?.session_id;
		if (session) seen.add(session);
	}
	return feed.filter((e) => {
		const known = seen.has(e.tabId) || (!!e.session && seen.has(e.session));
		seen.add(e.tabId);
		if (e.session) seen.add(e.session);
		return !known;
	});
}

/** Bring a tab to the front, whichever copy it runs in. */
export function showTab(tab: Tab) {
	ws.view = "worktree";
	store.selected = tab.worktreeId;
	ws.select(tab.worktreeId);
	ws.activate(tab.id);
}

/** The tab on screen that has the focus. */
export const isShown = (tab: Tab): boolean =>
	ws.view === "worktree" && ws.focusedGroup(ws.selected?.id ?? "")?.activeTab === tab.id;
