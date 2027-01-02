/** Owns: what happens in every project now (`doing.ts`), from the app's stores. Loaded after the app opened. */
import { openAgents } from "#lib/stores/openAgents.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { doingOf, doingWords } from "./doing.ts";

class Now {
	/** By repo id. */
	doing = $derived(doingOf(store.projects, store.live, openAgents(), (id) => !!ws.worktree(id)?.unread));
}
export const now = new Now();
export const wordsOf = (id: string): string[] => doingWords(now.doing.get(id));
export const doingIn = (id: string) => now.doing.get(id);
