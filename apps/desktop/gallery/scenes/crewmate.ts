import CrewMain from "#lib/place/CrewMain.svelte";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** A crewmate's page: what it does now and after, and its conversation. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: CrewMain },
	backend: withTeam.backend,
	setup: async () => {
		await withTeam.setup();
		const [{ crewNav }, { HOST }] = await Promise.all([
			import("#lib/crew/workspace/navigate.svelte.ts"),
			import("../crew.ts"),
		]);
		await crewNav.openChat(HOST, "c2");
	},
});
