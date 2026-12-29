/** A terminal that stopped drawing says so and offers to reload its view, never to end its program (#1573). */
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("../StuckView.svelte"),
	props: { onReload: () => {} },
	backend,
});
