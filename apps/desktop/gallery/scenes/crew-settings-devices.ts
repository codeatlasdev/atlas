import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** A crew server's settings, the devices section. */
export default scene({
	component: () => import("#lib/crew/settings/serverPage/ServerSettingsPage.svelte"),
	props: { panel: { kind: "settings", hostKey: HOST, section: "devices" } },
	backend: crewBackend(crewOf(3), [], { mobile_devices: { devices: [] } }),
	setup: () => bootCrew(),
});
