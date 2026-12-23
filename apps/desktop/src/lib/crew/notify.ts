import type { TaskEnded } from "#lib/crew.ts";
import { causeText, stoppedText } from "#lib/crew/chat/taskNotes.ts";
import type { SoundPref } from "#lib/crew/sound.ts";
import { m } from "#lib/i18n/m.ts";
import { plainText } from "#lib/plainText.ts";

/** A system notification of the Crew: what it says and which chime would already announce it (`noticeSound`). */
export interface CrewNotice {
	title: string;
	body: string;
	kind: "done" | "failed" | "needs_you";
}

/** What a finished task tells the owner as a system notification: nothing for a task that is still going, or that ended quiet. */
export function taskNotification(
	crewmateName: string | undefined,
	task: { state: string; result?: string; error?: string; outcome?: string; ended_because?: TaskEnded },
): CrewNotice | null {
	if (task.state !== "done" && task.state !== "failed") return null;
	// A quiet run (#690) had nothing to report: nobody is notified.
	if (task.outcome === "quiet") return null;
	const name = crewmateName ?? m.crew_nav_notify_fallback_name();
	if (task.state === "done") {
		// A system notification cannot render markdown: the marks go, the text of a code span stays.
		const body = (plainText(task.result ?? "") || m.crew_nav_notify_body_done()).slice(0, 120);
		return { title: m.crew_nav_notify_task_done({ name }), body, kind: "done" };
	}
	// Why and where it stopped first (#1229), then the error text, which may hold what neither says.
	const ended = task.ended_because;
	const said = [ended && causeText(ended), ended && stoppedText(ended), task.error].filter(Boolean);
	return {
		title: m.crew_nav_notify_task_failed({ name }),
		body: said.join("\n") || m.crew_nav_notify_body_failed(),
		kind: "failed",
	};
}

/** A held tool call: the crewmate needs the owner. */
export function approvalNotification(crewmateName: string | undefined, tool: string | undefined): CrewNotice {
	const name = crewmateName ?? m.crew_nav_notify_fallback_name();
	return {
		title: m.crew_nav_notify_needs_you({ name }),
		body: tool ? m.crew_nav_notify_wants_tool({ tool }) : m.crew_nav_notify_wants_tool_unknown(),
		kind: "needs_you",
	};
}

/**
 * Whether the system notification plays its own sound: the Settings switch is on, and the Crew chime (which plays for
 * a done task and for a crewmate that needs you, as chosen in Settings) is not already the sound of this event, so one
 * event is never two sounds.
 */
export function noticeSound(systemSound: boolean, chime: SoundPref, kind: CrewNotice["kind"]): boolean {
	if (!systemSound) return false;
	if (chime === "all") return kind === "failed";
	if (chime === "needs_you") return kind !== "needs_you";
	return true;
}
