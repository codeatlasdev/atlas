import ServerSettingsPage from "#lib/crew/settings/serverPage/ServerSettingsPage.svelte";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** A crew server's settings, the permissions section. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: {
		part: ServerSettingsPage,
		page: true,
		panel: { kind: "settings", hostKey: HOST, section: "permissions" },
	},
	backend: crewBackend(crewOf(3), [], { mobile_devices: { devices: [] } }),
	setup: async () => {
		await bootCrew();
		crewNav.openSettings({ hostKey: HOST, section: "permissions" });
	},
});
