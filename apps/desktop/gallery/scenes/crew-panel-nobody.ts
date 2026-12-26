import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The same panel with nobody on the crew. */
export default scene({
	component: () => import("#lib/crew/workspace/WorkspaceEmpty.svelte"),
	backend: crewBackend(crewOf(0)),
	setup: () => bootCrew(),
});
