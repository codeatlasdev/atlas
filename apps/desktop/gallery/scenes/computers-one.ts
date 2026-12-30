import ComputersPage from "#lib/place/ComputersPage.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** Only this computer. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ComputersPage },
	backend: {
		...withTeam.backend,
		...computerBackend,
		projects_list: withTeam.backend.projects_list,
		settings_get: {},
		ssh_config_hosts: [],
		ssh_status: {},
		computers_list: computerBackend.computers_list.slice(0, 1),
		computer_access: [],
	},
	setup: async () => {
		await withTeam.setup?.();
		await loadComputers();
	},
});
