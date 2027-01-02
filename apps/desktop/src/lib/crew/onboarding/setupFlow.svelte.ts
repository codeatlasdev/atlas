import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { Onboarding } from "./onboarding.svelte.ts";

/**
 * The flow an opening of the setup shows: the one left unfinished, or a new one. "Add a crew server" after one was
 * added starts blank (that server is in the list already); while one installs it shows that install.
 */
export function setupFlow(): Onboarding {
	const { start, mode, server } = crewOnboarding;
	crewOnboarding.start = null;
	crewOnboarding.mode = null;
	crewOnboarding.server = "";
	let flow = crewOnboarding.flow;
	if (start === "connect" && crewOnboarding.draft.server && !flow?.installRunning) {
		flow?.dispose();
		flow = null;
		crewOnboarding.keep({ address: "", port: "22", identity: "", server: "" });
	}
	if (server) crewOnboarding.keep({ server });
	else if (!crew.servers.some((h) => h.key === crewOnboarding.draft.server))
		crewOnboarding.keep({ server: "" });
	if (!flow) {
		const first = start ?? (crewOnboarding.draft.server ? "engine" : "connect");
		// A root of its own: the flow outlives the screen that first drew it, and its derived values with it.
		$effect.root(() => {
			flow = new Onboarding(first);
		});
		crewOnboarding.flow = flow!;
	} else if (!flow.installRunning && (start === "intro" || start === "engine")) {
		if (server) flow.launchedNow = server;
		flow.step = start;
	}
	if (mode && !flow!.installRunning) flow!.mode = mode;
	// The dialog has no tour: a wizard left on it resumes at the server form.
	if (crewOnboarding.shape === "dialog" && (flow!.step === "intro" || flow!.step === "how"))
		flow!.step = "connect";
	return flow!;
}
