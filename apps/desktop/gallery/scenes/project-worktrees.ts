import ProjectWorktrees from "#lib/place/ProjectWorktrees.svelte";
import { scene } from "../scene.ts";
import { copies, shop, worktreesScene } from "../worktrees.ts";

/** Many copies: some with work, most with nothing in them. */
export default scene({
	...worktreesScene(copies, (id) =>
		id === "wt1" ? "dirty" : id === "wt3" ? "unpushed" : null,
	),
	props: { part: ProjectWorktrees, inset: true, project: shop },
});
