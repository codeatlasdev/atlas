import { crewScene, PUSH } from "../crew-decision.ts";
import { scene } from "../scene.ts";

/** A held call on a computer whose device may not answer approvals. */
export default scene(
	crewScene({
		over: { pending_approval: PUSH },
		setup: async () => {
			const { crew } = await import("#lib/stores/crew.svelte.ts");
			// Only a server joined by code has a device record; the store holds it on the server's entry.
			crew.servers = crew.servers.map((s) => ({ ...s, device: { scopes: ["read", "act"] } }));
		},
	}),
);
