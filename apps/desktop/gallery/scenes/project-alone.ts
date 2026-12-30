import ProjectPage from "#lib/place/ProjectPage.svelte";
import { alone } from "../place.ts";
import { scene } from "../scene.ts";

/** Alone, no crew. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	...alone,
});
