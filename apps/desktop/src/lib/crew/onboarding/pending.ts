/** What was left of a server setup, for the ways back to it (checklist, Help, "Computers and servers"). */
import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { m } from "#lib/i18n/m.ts";

export interface PendingSetup {
	state: "installing" | "failed" | "engine" | "draft";
	/** The address typed, or the added server's. */
	name: string;
}

export function pendingSetup(): PendingSetup | null {
	const { flow, draft } = crewOnboarding;
	// A server removed since it was added leaves only what was typed.
	const server = draft.server ? crew.servers.find((h) => h.key === draft.server) : undefined;
	// Somebody already lives there: the setup is done, whoever signed the engine in.
	if (server?.crewmates.length && !flow?.installRunning) return null;
	const added = server !== undefined;
	const name = added ? draft.server.replace(/^ssh:/, "") : draft.address.trim();
	if (flow?.installRunning) return { state: "installing", name };
	if (added) return { state: "engine", name };
	if (flow?.failure) return { state: "failed", name };
	return name ? { state: "draft", name } : null;
}

export function pendingState(state: PendingSetup["state"]): string {
	switch (state) {
		case "installing":
			return m.onboarding_pending_installing();
		case "failed":
			return m.onboarding_pending_failed();
		case "engine":
			return m.onboarding_pending_engine();
		case "draft":
			return m.onboarding_pending_draft();
	}
}
