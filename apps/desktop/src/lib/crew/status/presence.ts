/**
 * Owns: the one vocabulary every crew surface uses to say what a crewmate is doing: the sidebar row, the first-mate
 * hero, the chat header and the board cards. `presenceOf` decides it (pure); `presenceLabel` words it. Unread is not a
 * presence: it is a separate blue dot beside it.
 */
import type { CrewmateState, CrewmateStatus, TaskState } from "#lib/crew.ts";
import { m } from "#lib/i18n/m.ts";

/** A crewmate that says it is working but shows no activity for this long is marked stale. */
export const STALE_MS = 10 * 60 * 1000;

/** How long a sent message or a started task may show no sign of its run before the header says it is still starting. */
export const STILL_STARTING_MS = 10_000;

export type Presence =
	| { kind: "offline" }
	| { kind: "updating" }
	| { kind: "archived" }
	| { kind: "paused" }
	| { kind: "needs_you"; count: number }
	| { kind: "starting"; slow: boolean }
	| { kind: "unknown" }
	| { kind: "stale" }
	| { kind: "working"; step?: string }
	| { kind: "failed" }
	| { kind: "queued"; count: number }
	| { kind: "idle" };

export type PresenceKind = Presence["kind"];

export interface PresenceInput {
	state: CrewmateState;
	status?: CrewmateStatus;
	queued?: number;
	/** The state of its last task. */
	lastState?: TaskState;
	/** Whether its crew server answered the last read; `false` is offline. */
	serverOk?: boolean;
	/** Its crew server announced an update and is within the window: not offline. */
	serverUpdating?: boolean;
	/** How many things wait for the person (held calls, questions, cards), when known; at least 1 when it needs you. */
	needs?: number;
	/** A message was just sent and its task is not running yet; `slow` once no sign of it came for too long. */
	starting?: false | "starting" | "slow";
	/** The step it is on, as hostd words it (`<tool> <argument>`), when known. */
	step?: string;
	/** When the last sign of activity of the running task happened (ms), when known. */
	activityAt?: number;
	now?: number;
}

/**
 * The one thing to say about a crewmate. The more urgent wins: its server is being updated or out of reach, then its standing (archived,
 * paused), then it waits for the person, then a message is on its way, then it went quiet, then what it is doing, then how the last task ended.
 */
export function presenceOf(i: PresenceInput): Presence {
	if (i.serverUpdating) return { kind: "updating" };
	if (i.serverOk === false) return { kind: "offline" };
	if (i.status === "archived") return { kind: "archived" };
	if (i.status === "paused") return { kind: "paused" };
	if (i.state === "needs_you") return { kind: "needs_you", count: Math.max(1, i.needs ?? 1) };
	if (i.starting) return { kind: "starting", slow: i.starting === "slow" };
	if (i.state === "unknown") return { kind: "unknown" };
	if (i.state === "working") {
		const quiet = i.activityAt !== undefined && (i.now ?? Date.now()) - i.activityAt > STALE_MS;
		return quiet ? { kind: "stale" } : { kind: "working", ...(i.step ? { step: i.step } : {}) };
	}
	if (i.lastState === "failed") return { kind: "failed" };
	if ((i.queued ?? 0) > 0) return { kind: "queued", count: i.queued ?? 0 };
	return { kind: "idle" };
}

/** What the surface reads: the label of a presence. `step` is the live step already in words (`stepPhrase`). */
export function presenceLabel(p: Presence, step?: string): string {
	switch (p.kind) {
		case "offline":
			return m.crew_workspace_status_offline();
		case "updating":
			return m.crew_workspace_sidebar_footer_server_updating();
		case "archived":
			return m.crew_status_archived();
		case "paused":
			return m.crew_status_paused();
		case "needs_you":
			return m.crew_chat_header_needs_you();
		case "starting":
			return p.slow ? m.crew_nav_header_still_starting() : m.crew_nav_header_starting();
		case "unknown":
			return m.crew_unknown_update();
		case "stale":
			return m.crew_nav_presence_stale();
		case "working":
			return step || m.crew_chat_header_working();
		case "failed":
			return m.crew_nav_presence_failed();
		case "queued":
			return m.crew_nav_presence_queued({ count: p.count });
		case "idle":
			return m.crew_workspace_status_idle();
	}
}

/** Whether a surface that has little room (a row's tag, a card) has anything to say beyond the dot. */
export const isQuiet = (p: Presence): boolean => p.kind === "idle" || p.kind === "working";
