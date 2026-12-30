import Sidebar from "#lib/components/Sidebar.svelte";
import { scene } from "../scene.ts";
import { crowdBackend, crowded } from "../crowd.ts";

export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Sidebar, onJump: () => {} },
	backend: crowdBackend,
	setup: () => crowded(),
});
