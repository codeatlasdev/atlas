/**
 * Owns: which crewmate task terminal the Crew workspace shows in place of the chat. Opening one only records the pty
 * here; it never touches the IDE workspace (its projects, tabs or view), so the terminal stays in the crewmate's own view.
 */
import type { PtySummary } from "#lib/host.ts";

export interface TaskTerminal {
	/** The crew server that runs the task (`""` is this computer). */
	hostKey: string;
	crewmateId: string;
	taskId?: string;
	/** The pty hostd labelled with the task's pane. */
	pty: PtySummary;
}

class TaskTerminalStore {
	open = $state.raw<TaskTerminal | null>(null);

	/** The terminal of this crewmate, when it is the one open. */
	of(hostKey: string, crewmateId: string): TaskTerminal | null {
		const t = this.open;
		return t && t.hostKey === hostKey && t.crewmateId === crewmateId ? t : null;
	}
}

export const taskTerminal = new TaskTerminalStore();
