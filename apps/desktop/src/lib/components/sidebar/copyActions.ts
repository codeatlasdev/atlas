/** What a menu does in one copy of a project: the worktree a conversation runs in, or a line of the project's page. */
import { api, type ProjectView } from "#lib/api.ts";
import { runCommand } from "#lib/keymap.svelte.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

export function newTerminal(id: string) {
	shell.select(id);
	void ws.newTerminal(id);
}

/** A chat runs on this computer: a copy over SSH gets an agent in a terminal. */
export async function newChat(id: string, host: string | null | undefined) {
	shell.select(id);
	if (host) await agents.launch(id, undefined, { ask: true });
	else await (await import("#lib/projectChat/chats.svelte.ts")).openNew(id);
}

/** The first conversation of a project: the same as New agent in its "+". */
export function startConversation(id: string) {
	shell.select(id);
	runCommand("atlas::NewAgentSession");
}

export const toggleStack = (p: ProjectView) =>
	store.run(`stack:${p.id}`, () => (p.running ? api.stop(p.id) : api.start(p.id)));
export const openEditor = (id: string) => store.run("ed", () => api.openEditor(id));
export const reveal = (id: string) => store.run("reveal", () => api.reveal(id));
