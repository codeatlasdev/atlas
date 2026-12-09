/** Delegation (#694): where a delegated task comes from and what a task that delegated waits for. Pure. */
import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
import { m } from "#lib/i18n/m.ts";

/** What a view can say of other crewmates and tasks; both answer `undefined` for what this client has not loaded. */
export interface DelegationLookup {
	/** A crewmate's name by id. */
	crewmateName(id: string): string | undefined;
	/** The name of the crewmate a task belongs to, by task id. */
	taskCrewmateName(taskId: string): string | undefined;
}

/** The lookup of a list of `{crewmate, task}` entries (the board's) and the crewmates a server listed. */
export function lookupOf(
	entries: { crewmate: Pick<Crewmate, "id" | "name">; task: Pick<CrewmateTask, "id"> }[],
	crewmates: Pick<Crewmate, "id" | "name">[] = [],
): DelegationLookup {
	const names = new Map<string, string>();
	for (const c of crewmates) names.set(c.id, c.name);
	const owners = new Map<string, string>();
	for (const e of entries) {
		names.set(e.crewmate.id, e.crewmate.name);
		owners.set(e.task.id, e.crewmate.name);
	}
	return { crewmateName: (id) => names.get(id), taskCrewmateName: (id) => owners.get(id) };
}

/** "Delegated by Ana" for a task another crewmate handed over; `undefined` for any other task or an unknown parent. */
export function delegatedByLine(task: CrewmateTask, lookup: DelegationLookup): string | undefined {
	const parent = task.source === "delegation" ? task.run?.parent : undefined;
	const name = parent && lookup.crewmateName(parent.crewmate);
	return name ? m.crew_workspace_board_delegated_by({ name }) : undefined;
}

/** "Waiting for Bruno" for a task that delegated with `wait` and has not heard back; `undefined` for any other task. */
export function waitingForLine(task: CrewmateTask, lookup: DelegationLookup): string | undefined {
	const w = task.run?.waiting_on;
	if (w?.kind !== "child") return undefined;
	const name = lookup.taskCrewmateName(w.ref);
	return name
		? m.crew_workspace_board_waiting_for_child({ name })
		: m.crew_workspace_board_waiting_for_delegated();
}
