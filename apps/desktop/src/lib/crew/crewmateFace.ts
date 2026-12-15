/**
 * Crewmate presence state (looks live in look.ts).
 * No side effects, no imports — safe to use in tests and SSR.
 */

/**
 * What the face draws. `thinking` (working, no tool call in flight) and `failed` (a task just failed: sheepish) are
 * moments of the face, mapped from live events by `faceStateOf`; they are never a wire state.
 */
export type CrewmateState = "idle" | "working" | "thinking" | "needs_you" | "failed" | "offline";

/** The face of a crewmate's wire state; a state a newer crew server added (`unknown`) rests like an idle one. */
export const faceOf = (state: "idle" | "working" | "needs_you" | "unknown"): CrewmateState =>
	state === "unknown" ? "idle" : state;

/**
 * How far in from the edge of its box the globe is drawn, as a fraction of the box (`CrewmateFace`'s viewBox starts 90
 * units before the globe, over 608). A layout that wants the drawing, not the box, on an edge pulls the box out by this.
 */
export const FACE_PAD = 90 / 608;
