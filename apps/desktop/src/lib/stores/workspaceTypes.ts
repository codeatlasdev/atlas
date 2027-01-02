/** Workspace document model: worktrees, tabs, groups, layouts and the persisted `Doc`. */

import type { ClosedTab } from "#lib/stores/tabs.ts";

export type TabKind =
	"terminal" | "editor" | "diff" | "browser" | "services" | "logs" | "config" | "pr" | "dashboard" | "chat";

export interface Tab {
	id: string;
	/** The copy of the project it runs in. The window it is in is the project's (`windows.ts`). */
	worktreeId: string;
	groupId: string;
	kind: TabKind;
	label: string;
	/** Custom label set by Rename; wins over the terminal title. */
	customLabel?: boolean;
	pty?: string;
	/**
	 * The pty is someone else's (a crewmate's task), only watched from this tab: closing the tab leaves it running,
	 * it is never restarted or reopened, and a crew server's (`host` is not "local") shows in xterm, not the native terminal.
	 */
	watch?: { host: string };
	/** argv/cwd the pty was created with (Restart after the process ended). */
	argv?: string[];
	cwd?: string;
	env?: Record<string, string>;
	/** The user took this agent tab to another worktree: its next Restart takes the omp session along. */
	moveSession?: boolean;
	path?: string;
	url?: string;
	agent?: string;
	/** The agent was typed by hand in a plain terminal: the tab is the agent's only while it runs there. */
	typed?: true;
	/** The agent's own session, as its resume flag takes it: Restart continues it. */
	session?: string;
	prNumber?: number;
	/** hostd's conversation: what a chat tab shows, and what an agent terminal goes back to. */
	conversation?: string;
	createdAt: number;
}

export interface TabGroup {
	id: string;
	/** The window it is a pane of: the id of the project's main checkout (`homeOf`). */
	worktreeId: string;
	activeTab: string | null;
	order: string[];
}

export type Layout =
	| { type: "leaf"; group: string }
	| { type: "split"; dir: "h" | "v"; first: Layout; second: Layout; ratio: number };

export interface Worktree {
	id: string;
	repoId: string;
	path: string;
	branch: string;
	baseRef: string;
	name: string;
	isMain: boolean;
	archived: boolean;
	pinned: boolean;
	unread: boolean;
	agent?: string;
	portOffset: number;
	createdAt: number;
	lastActivityAt: number;
	linkedPr?: number;
	/** `local` or `ssh:<alias>`. */
	hostId?: string;
	/** The computer it is on; absent means this one. */
	computer?: string;
	/** A plain folder (`ProjectView.kind === "folder"`): no Panel tab, no worktree crumb, explorer and editor only. */
	plain?: boolean;
	comment?: string;
}

export interface DiffComment {
	id: string;
	path: string;
	line: number;
	side: "old" | "new";
	text: string;
	resolved: boolean;
	sent?: boolean;
	createdAt: number;
}

export interface FeedEntry {
	ts: number;
	worktreeId: string;
	tabId: string;
	agent: string;
	state: string;
	text?: string;
	/** The agent's own session: the same one goes on in another tab after a resume. */
	session?: string;
}

/** A removed worktree's workspace state, see `goneStash.ts`. */
export interface GoneWorktree {
	at: number;
	worktree: Worktree;
	tabs: Tab[];
	groups: TabGroup[];
	layouts?: Layout;
	focusedGroup?: string;
	bottomGroup?: string;
	recentTabs?: string[];
	closed?: ClosedTab[];
	diffComments?: DiffComment[];
	commitDrafts?: CommitDraft;
	urlHistory?: string[];
}

/** What a person typed into Source Control and has not committed yet. */
export interface CommitDraft {
	message: string;
	instruction: string;
}

export interface Doc {
	version: 1;
	worktrees: Worktree[];
	tabs: Tab[];
	groups: TabGroup[];
	/** This and the other records of panes and tabs are per window: by the id of the project's main checkout. */
	layouts: Record<string, Layout>;
	/** The copy looked at: whose files, git and services are shown. */
	selected: string | null;
	focusedGroup: Record<string, string>;
	recentTabs: Record<string, string[]>;
	recentWorktrees: string[];
	diffComments: Record<string, DiffComment[]>;
	commitDrafts: Record<string, CommitDraft>;
	feed: FeedEntry[];
	urlHistory: Record<string, string[]>;
	/** The tab group shown in the bottom dock (outside the split tree). */
	bottomGroup: Record<string, string>;
	/** Recently closed tabs, newest last (⌘⇧T). */
	closed: Record<string, ClosedTab[]>;
	/** Terminals whose tab was closed and whose program was kept running: the sidebar opens them again. */
	detached: Tab[];
	/** Worktrees that left the registry, kept for Undo. */
	gone: Record<string, GoneWorktree>;
}

export function emptyDoc(): Doc {
	return {
		version: 1,
		worktrees: [],
		tabs: [],
		groups: [],
		layouts: {},
		selected: null,
		focusedGroup: {},
		recentTabs: {},
		recentWorktrees: [],
		diffComments: {},
		commitDrafts: {},
		feed: [],
		urlHistory: {},
		bottomGroup: {},
		closed: {},
		detached: [],
		gone: {},
	};
}

/** The pages of the whole window. */
export type Page = "agents" | "project" | "waiting" | "computers";
