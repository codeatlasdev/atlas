/** Owns: the way back from a crewmate's page or a crew view to the work of this computer. */
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** The open project's page; with no project, its empty screen. */
export function goProject(): void {
	ws.view = store.current ? "project" : "worktree";
}
