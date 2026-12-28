import { ws } from "#lib/stores/workspace.svelte.ts";

/**
 * UI state of the Action output drawer, shared by the header, the palette command, the
 * Panel's operation strip and the drawer itself.
 */
class ActionOutputState {
	open = $state(false);
	/** Run shown, per project; `null` follows the newest run. */
	selected = $state<Record<string, number | null>>({});

	/** Open the drawer, on `runId` or (default) the newest run. */
	show(project: string, runId: number | null = null) {
		// The drawer belongs to the project's page, which the Agents, Dashboard and file views hide (#1525).
		ws.view = "worktree";
		this.selected[project] = runId;
		this.open = true;
	}
}

export const actionOutput = new ActionOutputState();
