import AgentsView from "#lib/components/AgentsView.svelte";
import { scene } from "../scene.ts";
import { crowdBackend, crowded } from "../crowd.ts";

export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: AgentsView, mode: "agents" },
	backend: crowdBackend,
	setup: () => crowded("agents"),
});
