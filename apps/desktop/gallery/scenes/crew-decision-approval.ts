import { crewScene, PUSH } from "../crew-decision.ts";
import { scene } from "../scene.ts";

/** A crewmate's push held for the person, docked above the box. */
export default scene(crewScene({ over: { pending_approval: PUSH } }));
