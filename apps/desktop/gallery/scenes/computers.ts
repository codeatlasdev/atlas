import ComputersPage from "#lib/place/ComputersPage.svelte";
import { computerBackend } from "../computers.ts";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** Computers and servers: this computer, the other computers, a server also saved as SSH host, and a host apart. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ComputersPage },
	...withTeam,
	backend: {
		...withTeam.backend,
		computers_list: computerBackend.computers_list,
		computer_access: computerBackend.computer_access,
		ssh_config_hosts: ["prod"],
		ssh_status: {},
		// The server's own address saved as a host, and a host that is nothing else.
		settings_get: {
			sshHosts: [{ alias: "atlas-crew@box" }, { alias: "deploy@a-host-that-is-nothing-else" }],
		},
		computer_retry: null,
		computer_add: computerBackend.computer_add,
		computer_rename: null,
		computer_remove: null,
		computer_revoke: null,
		computer_share: computerBackend.computer_share,
		computer_share_cancel: null,
	},
	setup: async () => {
		await withTeam.setup?.();
		const { load } = await import("#lib/computers/actions.ts");
		await load();
	},
});
