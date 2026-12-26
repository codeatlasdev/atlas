import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** The Crew sidebar with 8 crewmates. */
export default scene({
	component: () => import("#lib/crew/workspace/CrewSidebar.svelte"),
	props: { onintegrations: () => {}, onsettings: () => {}, onhelp: () => {} },
	frame: "frame-row",
	backend: crewBackend(crewOf(8)),
	setup: () => bootCrew(),
});
