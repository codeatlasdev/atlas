/**
 * The crew server setup as the rest of the app sees it: whether it is on screen and in which shape, and what was typed
 * and chosen for a server that is not ready yet. Nothing here loads the setup's own code.
 *
 * Two shapes over one flow (`onboarding/onboarding.svelte.ts`): the **wizard** is the first run (and "Replay
 * onboarding"), full window; the **dialog** is "Add a crew server" from inside the app, which keeps the app around it.
 * Leaving either one (Skip, Cancel, Esc) loses nothing: the flow is kept, an install goes on, and the checklist, Help and
 * "Computers and servers" offer the way back (`resume`).
 */
import type { Onboarding } from "./onboarding/onboarding.svelte.ts";

export const SEEN_KEY = "crew:onboarding:seen";
const DRAFT_KEY = "crew:setup:draft";

/** Where an opening starts: the tour of the first run, "Add a crew server", or the engines of a server already added. */
export type OnboardingStart = "intro" | "connect" | "engine";

/** What was typed and chosen, kept on this computer until the server is ready. Never a password. */
export interface SetupDraft {
	mode: "ssh" | "join";
	address: string;
	port: string;
	browsers: boolean;
	/** The private key file picked; "" lets ssh find it. */
	identity: string;
	/** Host key of a server that was added and still has no engine signed in. */
	server: string;
}

const blank = (): SetupDraft => ({
	mode: "ssh",
	address: "",
	port: "22",
	browsers: false,
	identity: "",
	server: "",
});

function stored(): SetupDraft {
	try {
		return { ...blank(), ...JSON.parse(localStorage.getItem(DRAFT_KEY) ?? "{}") };
	} catch {
		return blank();
	}
}

export const crewOnboarding = $state({
	open: false,
	shape: "wizard" as "wizard" | "dialog",
	/** The step the next opening goes to; the flow takes it when it comes on screen. Null keeps the step it is on. */
	start: "intro" as OnboardingStart | null,
	/** The way in an opening asks for: "Join with a code or link" is asked by name, else the draft's. */
	mode: null as "ssh" | "join" | null,
	/** The server an opening on `engine` is about. */
	server: "",
	draft: stored(),
	/** The flow under way: made when the setup first comes on screen, kept while there is something to come back to. */
	flow: null as Onboarding | null,

	/** Show the setup: `intro` is the first run's wizard, anything else the dialog over whatever is on screen. */
	openAt(step: OnboardingStart, mode: "ssh" | "join" | null = null, server = "") {
		this.start = step;
		this.shape = step === "intro" ? "wizard" : "dialog";
		this.mode = mode;
		this.server = server;
		this.open = true;
	},

	/** Back to the setup that was left, where it was left. */
	resume() {
		this.start = null;
		this.shape = "dialog";
		this.mode = null;
		this.server = "";
		this.open = true;
	},

	/** Change what is kept and write it down. */
	keep(patch: Partial<SetupDraft>) {
		Object.assign(this.draft, patch);
		try {
			localStorage.setItem(DRAFT_KEY, JSON.stringify(this.draft));
		} catch {
			/* private browsing: kept until the app closes */
		}
	},

	/** Nothing to come back to: the server is ready, or the person threw the setup away. */
	discard() {
		this.open = false;
		this.flow?.dispose();
		this.flow = null;
		this.draft = blank();
		try {
			localStorage.removeItem(DRAFT_KEY);
		} catch {
			/* private browsing */
		}
	},
});

/** Show the onboarding again from the first step. */
export function replayCrewOnboarding() {
	localStorage.removeItem(SEEN_KEY);
	crewOnboarding.openAt("intro");
}
