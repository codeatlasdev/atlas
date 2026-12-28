/**
 * The crewmate's reactions to what happens to it, as decisions (pure, no store, no DOM): which face it wears, and
 * whether a task that just ended is a moment to celebrate or to look sheepish. `life.svelte.ts` feeds these from the
 * live crew list; CrewmateFace only plays the result.
 */
import type { Crewmate, CrewmateLast } from "#lib/crew.ts";
import type { CrewmateState as FaceState } from "#lib/crew/crewmateFace.ts";
import type { Turn } from "#lib/chat/model.ts";
import { currentCall } from "#lib/crew/run/turn.ts";

/** How long the sheepish face stays before the crewmate is itself again (unless the person acts first). */
export const SHEEPISH_MS = 4000;

const ENDED = new Set(["done", "failed", "cancelled"]);

/**
 * How the task `last` names ended between two reads of the same crewmate, or null. Only the very same task counts
 * (same `ts`, still unfinished before): a first list, a different task, or a task that was already over is no news.
 */
export function endOfLast(
	prev: CrewmateLast | undefined,
	next: CrewmateLast | undefined,
): "done" | "failed" | null {
	if (!prev || !next || prev.ts !== next.ts || ENDED.has(prev.state)) return null;
	return next.state === "done" || next.state === "failed" ? next.state : null;
}

/** What a task that ended while the app was watching makes the crewmate do. */
export type Reaction = "celebrate" | "sheepish";

/**
 * The reaction to a crewmate going from `prev` to `next`. `prev` is undefined for a crewmate the app did not know yet
 * (the list arriving), `watching` is false while the window rests or is hidden (the person did not see it end), and
 * `celebrations` is the person's switch: it silences the celebration only, a failure is still shown.
 */
export function reactionTo(
	prev: Pick<Crewmate, "last"> | undefined,
	next: Pick<Crewmate, "last">,
	o: { watching: boolean; celebrations: boolean },
): Reaction | null {
	if (!prev || !o.watching) return null;
	const ended = endOfLast(prev.last, next.last);
	if (ended === "failed") return "sheepish";
	if (ended === "done" && o.celebrations) return "celebrate";
	return null;
}

/**
 * Whether a tool call is running in the run of the task: `undefined` when no run events are known (an older crew
 * server, or the first one has not arrived), so the crewmate keeps its plain working face.
 */
export function toolRunningIn(turn: Turn | undefined): boolean | undefined {
	return turn ? currentCall(turn) !== undefined : undefined;
}

/**
 * The face of a crewmate from what is known now, by priority: asleep, needing the person, working (thinking while
 * the run has no call in flight), a task that just failed, at rest. Mapped on every read, never stored.
 */
export function faceStateOf(i: {
	offline: boolean;
	state: "idle" | "working" | "needs_you" | "unknown";
	/** A message was just sent and the task does not exist yet. */
	sending?: boolean;
	/** `toolRunningIn` of its running task. */
	toolRunning?: boolean;
	/** A task failed a moment ago (`life.sheepishOf`). */
	sheepish?: boolean;
}): FaceState {
	if (i.offline) return "offline";
	if (i.state === "needs_you") return "needs_you";
	if (i.state === "working" || i.sending) return i.toolRunning === false ? "thinking" : "working";
	return i.sheepish ? "failed" : "idle";
}
