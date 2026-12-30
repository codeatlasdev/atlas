import WaitingView from "#lib/place/WaitingView.svelte";
import { withTeam } from "../place.ts";
import { scene } from "../scene.ts";

/** Waiting for you. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: WaitingView },
	...withTeam,
});
