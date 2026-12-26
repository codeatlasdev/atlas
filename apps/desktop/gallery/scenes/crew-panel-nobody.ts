import WorkspaceEmpty from "#lib/crew/workspace/WorkspaceEmpty.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The same panel with nobody on the crew. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: WorkspaceEmpty },
	backend: crewBackend(crewOf(0)),
	setup: () => bootCrew(),
});
