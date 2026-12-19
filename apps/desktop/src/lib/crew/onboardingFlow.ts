/**
 * State machine for the Crewmates first-run onboarding flow.
 * Pure: no side effects, no imports from Svelte or the store.
 */

export type OnboardingStep = "intro" | "how" | "connect" | "engine" | "ready";

export interface OnboardingState {
	step: OnboardingStep;
	hasHost: boolean;
	/** The person is joining a server with a pairing link: nothing to install and no engine to sign in after it. */
	joining?: boolean;
}

export const INITIAL_STEP: OnboardingStep = "intro";

/** Advance one step forward. Returns "done" when the flow is complete. */
export function nextStep(state: OnboardingState): OnboardingStep | "done" {
	switch (state.step) {
		case "intro":
			return "how";
		case "how":
			return state.hasHost ? "engine" : "connect";
		case "connect":
			return "engine";
		case "engine":
			return "ready";
		case "ready":
			return "done";
		default:
			return "done";
	}
}

/** Go back one step. Returns null if already at intro. */
export function prevStep(state: OnboardingState): OnboardingStep | null {
	switch (state.step) {
		case "how":
			return "intro";
		case "connect":
			return "how";
		case "engine":
			return state.hasHost ? "how" : "connect";
		case "ready":
			return "engine";
		default:
			return null;
	}
}

/** Skip directly to end. */
export function skipToEnd(_step: OnboardingStep): "done" {
	return "done";
}

/**
 * Whether to auto-show the onboarding.
 * Show when: not seen before AND no crewmates exist yet.
 */
export function shouldShow(seen: boolean, hasCrewmates: boolean): boolean {
	return !seen && !hasCrewmates;
}

/** The informational steps (labeled "N of 2"). */
export const INFO_STEPS: OnboardingStep[] = ["intro", "how"];

/** Index within INFO_STEPS (0-based), or -1 if not an info step. */
export function infoStepIndex(step: OnboardingStep): number {
	return INFO_STEPS.indexOf(step);
}

/**
 * Progress fraction [0, 1] for the thin progress bar.
 * Accounts for the skipped connect step when hasHost is true, and for a join, which ends the flow at the connect step
 * (the last slot is the finish).
 */
export function stepProgress(state: OnboardingState): number {
	const steps: string[] =
		state.joining && state.step === "connect"
			? ["intro", "how", "connect", "done"]
			: state.hasHost
				? ["intro", "how", "engine", "ready"]
				: ["intro", "how", "connect", "engine", "ready"];
	const idx = steps.indexOf(state.step);
	if (idx < 0) return 1;
	return (idx + 1) / steps.length;
}
