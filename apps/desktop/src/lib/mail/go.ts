/** From a message to the agent it names: its tab, or nothing when it has none here. */
import { store } from "#lib/stores/projects.svelte.ts";
import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
import { mail } from "./mail.svelte.ts";
import type { AgentName } from "./types.ts";

export function tabOf(name: AgentName, known?: string): Tab | undefined {
	const id = known ?? mail.names.find((n) => n.name === name)?.tab;
	if (!id) return undefined;
	return ws.doc.tabs.find((t) => t.pty === id || t.conversation === id || t.id === id);
}

export function goTo(tab: Tab) {
	ws.view = "worktree";
	store.selected = tab.worktreeId;
	ws.select(tab.worktreeId);
	ws.activate(tab.id);
}
