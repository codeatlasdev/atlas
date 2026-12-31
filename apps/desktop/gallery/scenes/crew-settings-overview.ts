import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import ServerHome from "../ServerHome.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** A crew server's settings, the overview section. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: ServerHome, page: true },
	backend: crewBackend(crewOf(3), [], { mobile_devices: { devices: [] } }),
	setup: async () => {
		await bootCrew();
		crewNav.openSettings({ hostKey: HOST, section: "overview" });
	},
});
