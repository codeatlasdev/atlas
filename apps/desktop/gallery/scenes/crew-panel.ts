import WorkspaceEmpty from "#lib/crew/workspace/WorkspaceEmpty.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The panel with no crewmate open. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: WorkspaceEmpty },
	backend: crewBackend(crewOf(8)),
	setup: () => bootCrew(),
});
