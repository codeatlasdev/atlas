/**
 * Crewmate presence state (looks live in look.ts).
 * No side effects, no imports — safe to use in tests and SSR.
 */

export type CrewmateState = "idle" | "working" | "needs_you" | "offline";

/** The face of a crewmate's wire state; a state a newer crew server added (`unknown`) rests like an idle one. */
export const faceOf = (state: "idle" | "working" | "needs_you" | "unknown"): CrewmateState =>
	state === "unknown" ? "idle" : state;
