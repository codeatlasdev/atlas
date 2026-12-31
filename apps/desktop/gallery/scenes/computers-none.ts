import ComputersPage from "#lib/place/ComputersPage.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";

/** Nothing but this computer: no other computer, no server, no saved host. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ComputersPage },
	backend: {
		...computerBackend,
		projects_list: backend.projects_list,
		host_call: hostd({ fs_read: { data: "", truncated: false } }),
		settings_get: {},
		ssh_config_hosts: [],
		ssh_status: {},
		computers_list: computerBackend.computers_list.slice(0, 1),
		computer_access: [],
		crew_servers_list: [],
	},
	setup: loadComputers,
});
