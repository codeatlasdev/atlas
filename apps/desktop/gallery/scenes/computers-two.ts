import ComputersPage from "#lib/place/ComputersPage.svelte";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";
import base from "./computers.ts";

/** Two crew servers, one also saved as an SSH host, and a saved host that is nothing else. */
export default scene({
	...base,
	backend: {
		...base.backend,
		crew_servers_list: [
			...(withTeam.backend.crew_servers_list as object[]),
			{ host: "atlas-crew@a-second-server-with-a-long-name", name: "a-second-server-with-a-long-name" },
		],
		computers_list: (base.backend.computers_list as object[]).slice(0, 1),
		computer_access: [],
	},
	props: { part: ComputersPage },
});
