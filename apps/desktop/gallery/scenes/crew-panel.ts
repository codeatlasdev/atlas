import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The panel with no crewmate open. */
export default scene({
	component: () => import("#lib/crew/workspace/WorkspaceEmpty.svelte"),
	backend: crewBackend(crewOf(8)),
	setup: () => bootCrew(),
});
