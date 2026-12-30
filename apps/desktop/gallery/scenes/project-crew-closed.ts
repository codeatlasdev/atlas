import ProjectPage from "#lib/place/ProjectPage.svelte";
import { scene } from "../scene.ts";
import { sight, withSight } from "../talk.ts";

/** Who sees my agents, with every reason a server cannot be told. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	...withSight(sight.closed),
	open: () => document.querySelector<HTMLButtonElement>("button.sees")?.click(),
});
