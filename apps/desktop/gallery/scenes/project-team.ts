import ProjectPage from "#lib/place/ProjectPage.svelte";
import { withTeam } from "../place.ts";
import { scene } from "../scene.ts";

/** A project with a team. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	...withTeam,
});
