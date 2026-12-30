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
	/** The way in the connect step opens on: the owner's SSH, or "Join with a code or link". */
	mode: "ssh" as "ssh" | "join",
	/** What was typed for a server that is not added yet: still there after Skip. Never a password. */
	address: "",
	port: "22",
	/** Show the onboarding in the Atlas Crew workspace, on `step` ("connect" is "Add a crew server": no tour first), on the join way in when `mode` says so. */
	openAt(step: OnboardingStart, mode: "ssh" | "join" = "ssh") {
		this.start = step;
		this.mode = mode;
		ws.appMode = "crew";
		this.open = true;
	},
});

/** Show the onboarding again from the first step, in the Atlas Crew workspace. */
export function replayCrewOnboarding() {
	localStorage.removeItem(SEEN_KEY);
	crewOnboarding.openAt("intro");
}
