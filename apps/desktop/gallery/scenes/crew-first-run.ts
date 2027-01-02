import { scene } from "../scene.ts";
import { crewBackend, crewOf } from "../crew.ts";

/** The first run of the crew: the wizard over the whole window, the window's own buttons included (#1591). */
export default scene({
	component: () => import("../CrewSetup.svelte"),
	props: { at: "intro" },
	backend: crewBackend(crewOf(0)),
});
