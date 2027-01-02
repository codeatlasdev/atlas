import { scene } from "../scene.ts";
import { crewBackend, crewOf } from "../crew.ts";

/** "Add a crew server" from inside the app: a dialog with the setup's connect form. */
export default scene({
	component: () => import("../CrewSetup.svelte"),
	backend: crewBackend(crewOf(0)),
});
