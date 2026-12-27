/** A menu at a point in the middle of the window, taller than the room on either side of it (#1531). */
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("../PointMenu.svelte"),
	// About 450 px of items: more than half of either window.
	props: { count: 14 },
	backend,
});
