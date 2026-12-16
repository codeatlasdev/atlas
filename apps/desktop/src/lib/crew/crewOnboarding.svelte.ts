/**
 * Whether the Atlas Crew onboarding is showing, shared so it can be (re)opened from anywhere: the workspace's "?"
 * button, the command palette and Settings → Atlas Crew ("Replay onboarding"), not only on the first run.
 */
import { ws } from "#lib/stores/workspace.svelte.ts";

export const SEEN_KEY = "crew:onboarding:seen";

/** The steps the onboarding can be opened on: the start, or straight at "Add a crew server". */
export type OnboardingStart = "intro" | "connect";

export const crewOnboarding = $state({
	open: false,
	/** The step the next opening starts on; the onboarding takes it when it mounts. */
	start: "intro" as OnboardingStart,
	/** Show the onboarding in the Atlas Crew workspace, on `step` ("connect" is "Add a crew server": no tour first). */
	openAt(step: OnboardingStart) {
		this.start = step;
		ws.appMode = "crew";
		this.open = true;
	},
});

/** Show the onboarding again from the first step, in the Atlas Crew workspace. */
export function replayCrewOnboarding() {
	localStorage.removeItem(SEEN_KEY);
	crewOnboarding.openAt("intro");
}
