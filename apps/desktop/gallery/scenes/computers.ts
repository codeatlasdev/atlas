import ComputersPage from "#lib/place/ComputersPage.svelte";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** Computers and servers: this computer and one server with three crewmates. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ComputersPage },
	...withTeam,
});
