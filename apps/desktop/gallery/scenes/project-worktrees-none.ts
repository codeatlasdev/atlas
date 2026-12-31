import ProjectPage from "#lib/place/ProjectPage.svelte";
import { scene } from "../scene.ts";
import { shop, worktreesScene } from "../worktrees.ts";

/** A project with no linked copy: the page has no section of worktrees. */
export default scene({
	...worktreesScene([]),
	props: { part: ProjectPage, project: shop },
});
