import { scene } from "../scene.ts";
import { crewBackend, crewOf } from "../crew.ts";

/** "Add a crew server" while the install runs: the steps are in the dialog and it can be left running. */
export default scene({
	component: () => import("../CrewSetup.svelte"),
	backend: {
		...crewBackend(crewOf(0)),
		ssh_key_resolve: { ssh_found: true, key: { identity: "/home/me/.ssh/id_ed25519" } },
		ssh_connect_check: null,
		crew_server_install: () => new Promise(() => {}),
	},
});
