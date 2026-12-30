import { scene } from "../scene.ts";
import { crewBackend, crewOf } from "../crew.ts";

/** "Add a crew server": the setup takes the whole window, the window's own buttons included (#1591). */
export default scene({
	component: () => import("../CrewSetup.svelte"),
	props: { ondone: () => {} },
	backend: crewBackend(crewOf(0)),
});
