/**
 * Owns: where an empty chat works, this folder or a new worktree of the project: the person's last answer per project,
 * the branch name proposed from the first message, and the move of the chat into the worktree it asked for.
 */
import { loadDraft, type Attachment } from "#lib/chat/draft.ts";
import { liveChat, openChat } from "#lib/projectChat/chats.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";

export type Where = "here" | "new";

export interface Held {
	text: string;
	images: Attachment[];
}

const KEY = "atlas.chatWhere";

function remembered(): Record<string, Where> {
	try {
		return JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
	} catch {
		return {};
	}
}

export const whereOf = (repoId: string): Where => remembered()[repoId] ?? "here";

/** The key of what is written in a worktree before there is a chat to hold it. */
export const draftOf = (worktreeId: string) => `new:${worktreeId}`;

export const keepWhere = (repoId: string, where: Where) =>
	localStorage.setItem(KEY, JSON.stringify({ ...remembered(), [repoId]: where }));

/** The empty chat goes to another project with what is typed in it. */
export async function moveToProject(tab: Tab, agent: string, worktreeId: string): Promise<void> {
	const next = await openChat(worktreeId, agent, { draft: () => loadDraft(tab.conversation!) });
	if (next) ws.closeTab(tab.id);
}

/**
 * Create the worktree and carry the chat there: what was sent meanwhile (`held`, which may still grow) goes in order,
 * what is being typed stays typed, and the empty tab left behind closes. `false`: nothing moved.
 */
export async function moveToWorktree(tab: Tab, agent: string, name: string, held: Held[]): Promise<boolean> {
	const repoId = ws.worktree(tab.worktreeId)?.repoId;
	if (!repoId) return false;
	const worktreeId = await worktrees.create({ repoId, name }, { terminal: false });
	if (!worktreeId) return false;
	const next = await openChat(worktreeId, agent, { draft: () => loadDraft(tab.conversation!) });
	if (!next?.conversation) return false;
	const chat = liveChat(next.conversation).conversation;
	await chat.open();
	// By index: messages sent while the earlier ones go are picked up too.
	for (let i = 0; i < held.length; i++) await chat.send(held[i]!.text, held[i]!.images);
	ws.closeTab(tab.id);
	return true;
}
