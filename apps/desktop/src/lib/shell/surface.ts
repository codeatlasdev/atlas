/** Owns: what fills the window right now, for the commands that only mean something on one side (`Command.on`). */
import type { Surface } from "#lib/keymap.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

export const surface = (): Surface =>
	ws.appMode === "crew" ? "crew" : ws.view === "worktree" ? "projects" : ws.view;
