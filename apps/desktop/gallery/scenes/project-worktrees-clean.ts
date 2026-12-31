import ProjectWorktrees from "#lib/place/ProjectWorktrees.svelte";
import { scene } from "../scene.ts";
import { copies, shop, worktreesScene } from "../worktrees.ts";

/** Every copy has nothing in it. */
export default scene({
	...worktreesScene(copies.slice(0, 3)),
	props: { part: ProjectWorktrees, inset: true, project: shop },
});
