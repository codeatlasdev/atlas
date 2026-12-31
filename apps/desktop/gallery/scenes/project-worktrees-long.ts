import ProjectWorktrees from "#lib/place/ProjectWorktrees.svelte";
import { scene } from "../scene.ts";
import { copies, shop, worktreesScene } from "../worktrees.ts";

const long =
	"feat/checkout-keeps-the-cart-when-the-payment-provider-times-out-and-retries-it";

/** A very long branch name, and a copy whose name is not its branch. */
export default scene({
	...worktreesScene(
		[
			{ ...copies[0]!, branch: long },
			{ ...copies[1]!, branch: "release" },
		],
		(id) => (id === "wt0" ? "dirty" : "unpushed"),
	),
	props: { part: ProjectWorktrees, inset: true, project: shop },
});
