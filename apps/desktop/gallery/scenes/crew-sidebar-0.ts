import CrewSidebar from "#lib/crew/workspace/CrewSidebar.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The Crew sidebar with 0 crewmates. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewSidebar, onintegrations: () => {}, onsettings: () => {}, onhelp: () => {} },
	frame: "frame-row",
	backend: crewBackend(crewOf(0)),
	setup: () => bootCrew(),
});
