import ProjectPage from "#lib/place/ProjectPage.svelte";
import { scene } from "../scene.ts";
import { sight, withSight } from "../talk.ts";

/** What was said between the crew and the person's agents, on the project's page. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	...withSight(sight.seen, true),
});
