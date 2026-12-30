import CrewList from "#lib/place/CrewList.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The sidebar's crewmates outside a project, with 1 crewmates. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewList, open: true },
	frame: "frame-row",
	backend: crewBackend(crewOf(1)),
	setup: () => bootCrew(),
});
