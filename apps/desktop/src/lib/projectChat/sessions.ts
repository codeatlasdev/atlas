/**
 * Owns: the conversations a person can go back to on this computer, of every engine and wherever they ran (hostd's
 * `chat_sessions`), and going to one: its tab, the terminal it is open in, or a chat that goes on with it.
 */
import { toast } from "@codeatlasdev/ui";
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { chatOf, showChat } from "#lib/projectChat/chats.svelte.ts";
import { goTab, goWorktree } from "#lib/shell/navigate.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";

export interface Session {
	agent: string;
	/** The engine's own id; `null` before the engine gave one. */
	session_id: string | null;
	/** The chat of Atlas it is. */
	conversation?: string;
	title: string | null;
	/** What the person first said, when the title is another. */
	prompt?: string;
	/** The folder it began in. */
	cwd: string;
	updated_ms: number;
	/** The engine's own file of it. */
	file?: string;
	/** Where it is open right now. */
	open?: { in: "chat" | "terminal"; state: string; pane?: string };
	/** Something that is not Atlas wrote in it a moment ago. */
	outside?: boolean;
	folder_gone?: boolean;
	/** What points at it in a message. */
	mark?: string;
}

export interface Sessions {
	sessions: Session[];
	/** There are others past the limit. */
	more: boolean;
	/** Chats whose record this hostd cannot read, and why. */
	unreadable?: { conversation: string; code: string }[];
}

export type Scope = "workspace" | "project" | "all";

/** The folders of `scope`, for `cwds`: none is everywhere. */
export function foldersOf(worktreeId: string, scope: Scope): string[] {
	const w = ws.worktree(worktreeId);
	if (!w || scope === "all") return [];
	if (scope === "workspace") return [w.path];
	const roots = store.projects.filter((p) => p.id === w.repoId || p.parent === w.repoId).map((p) => p.root);
	// Worktrees live together under one folder per project: that folder has the sessions of those that were deleted.
	const homes = [...roots, w.path].map((r) => /^.*\/\.atlas\/worktrees\/[^/]+(?=\/)/.exec(r)?.[0]);
	return [...new Set([...roots, w.path, ...homes.filter((h) => h !== undefined)])];
}

/** One that can be gone on with: an engine that keeps no id of it leaves nothing to go on with. */
export const usable = (s: Session) => !!(s.conversation || s.session_id);

/** The identity of a row: a session that becomes a chat stays the same one. */
export const keyOf = (s: Session) => `${s.agent}:${s.session_id ?? s.conversation}`;

export async function listSessions(args: {
	cwds: string[];
	query?: string;
	limit?: number;
}): Promise<Sessions> {
	const r = await hostCall<Sessions>("chat_sessions", args);
	return { ...r, sessions: dedupeBy(r.sessions, keyOf) };
}

export type When = "open" | "today" | "yesterday" | "earlier";

/** The rows under their headings, in the order they came: what is open is first already. */
export function byWhen(sessions: readonly Session[], now = Date.now()): { when: When; rows: Session[] }[] {
	const midnight = new Date(now).setHours(0, 0, 0, 0);
	const before = new Date(midnight).setDate(new Date(midnight).getDate() - 1);
	const of = (s: Session): When =>
		s.open ? "open" : s.updated_ms >= midnight ? "today" : s.updated_ms >= before ? "yesterday" : "earlier";
	const groups = new Map<When, Session[]>();
	for (const s of sessions) {
		const when = of(s);
		if (!groups.has(when)) groups.set(when, []);
		groups.get(when)!.push(s);
	}
	return [...groups].map(([when, rows]) => ({ when, rows }));
}

/** The worktree `cwd` is in: the innermost one, or none. */
function worktreeOf(cwd: string) {
	return ws.doc.worktrees
		.filter((w) => !w.hostId && (cwd === w.path || cwd.startsWith(`${w.path}/`)))
		.sort((a, b) => b.path.length - a.path.length)[0];
}

export interface From {
	/** Where the person is: a session whose folder is gone, or is no worktree of Atlas, goes on here. */
	worktreeId: string;
	groupId?: string | undefined;
	/** An empty chat: the session takes its place. */
	instead?: Tab | undefined;
}

/** Go to `s`. What is open is shown where it is, never started a second time. */
export async function goSession(s: Session, from: From): Promise<void> {
	const shown = ws.doc.tabs.find(
		(t) => (s.conversation && t.conversation === s.conversation) || (s.open?.pane && t.id === s.open.pane),
	);
	if (shown) return goTab(shown.id, false);
	if (s.outside) {
		const go = await confirmDialog(m.project_chat_session_outside_title(), {
			description: m.project_chat_session_outside_description(),
			confirmLabel: m.project_chat_session_outside_go(),
		});
		if (!go) return;
	}
	const worktreeId = (s.folder_gone ? undefined : worktreeOf(s.cwd)?.id) ?? from.worktreeId;
	const conversation =
		s.conversation ?? (await chatOf(worktreeId, s.agent, { session: s.session_id ?? undefined }));
	if (!conversation) return;
	const here = ws.home(worktreeId) === ws.home(from.worktreeId);
	if (!here) goWorktree(worktreeId);
	showChat(worktreeId, s.agent, conversation, here ? from.groupId : undefined);
	if (from.instead && here) ws.closeTab(from.instead.id);
}

/** The newest session of the worktree's folder. */
export async function openLast(worktreeId: string): Promise<void> {
	const cwds = foldersOf(worktreeId, "workspace");
	const last = (await listSessions({ cwds, limit: 20 })).sessions.find(usable);
	if (last) await goSession(last, { worktreeId });
	else toast.info(m.project_chat_none());
}
