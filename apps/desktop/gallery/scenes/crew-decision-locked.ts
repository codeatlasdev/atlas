import { crewScene, PUSH } from "../crew-decision.ts";
import { scene } from "../scene.ts";

/** A held call on a computer whose device may not answer approvals. */
export default scene(
	crewScene({
		over: { pending_approval: PUSH },
		more: { crew_servers_device: { scopes: ["read", "act"] } },
	}),
);
