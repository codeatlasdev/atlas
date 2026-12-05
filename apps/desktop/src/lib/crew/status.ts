/**
 * One crewmate's standing as the desktop reads it: `active | paused | archived` (the `status` of a `crewmate_list`
 * entry) and the three commands that change it. Pure (no Tauri/Svelte). Not the crew-wide kill switch (`pause.ts`).
 *
 * A crew server lists the `crewmate_status` capability in `info.caps` when it has these commands; an older one has
 * neither the commands nor the field, so the screens show no badge and offer no action for it.
 */
import type { Crewmate, CrewmateStatus } from "#lib/crew.ts";

/** The `info.caps` entry of a crew server that knows crewmate statuses. */
export const STATUS_CAP = "crewmate_status";

/** What a person can do to a crewmate; "restore" and "resume" are the same command, worded by where it starts. */
export type StatusAction = "pause" | "resume" | "archive" | "restore";

/** The hostd command of each action (`args: {id}`). */
export const STATUS_COMMAND: Record<StatusAction, string> = {
	pause: "crewmate_pause",
	resume: "crewmate_resume",
	restore: "crewmate_resume",
	archive: "crewmate_archive",
};

/** The status of `c`: a missing one (an older crew server) is active. */
export const statusOf = (c: Pick<Crewmate, "status">): CrewmateStatus => c.status ?? "active";

/** Whether an `info` reply's `caps` says the server has crewmate statuses. */
export const hasStatusCap = (caps: unknown): boolean => Array.isArray(caps) && caps.includes(STATUS_CAP);

/** The actions offered for a crewmate: none for an unknown status or a server without the capability. */
export function statusActions(status: CrewmateStatus, supported: boolean): StatusAction[] {
	if (!supported) return [];
	switch (status) {
		case "active":
			return ["pause", "archive"];
		case "paused":
			return ["resume", "archive"];
		case "archived":
			return ["restore"];
		default:
			return [];
	}
}
