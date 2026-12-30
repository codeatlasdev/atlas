import ProjectPage from "#lib/place/ProjectPage.svelte";
import { scene } from "../scene.ts";
import { sight, withSight } from "../talk.ts";

/** The project's crew sees the person's agents, on two servers. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	...withSight(sight.seen, false),
});
