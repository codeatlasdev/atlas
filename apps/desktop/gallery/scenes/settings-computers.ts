import status from "#lib/__fixtures__/ssh-status.json";
import ComputersSettings from "#lib/components/ComputersSettings.svelte";
import { computerBackend, loadComputers, placed } from "../computers.ts";
import { scene } from "../scene.ts";

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: ComputersSettings },
	backend: {
		...computerBackend,
		projects_list: placed,
		settings_get: { sshHosts: [{ alias: "prod" }, { alias: "deploy@prod" }] },
		ssh_config_hosts: ["prod", "nohost"],
		ssh_status: { prod: status.connected },
		ssh_test: { home: "/home/deploy", arch: "x86_64", os: "linux", atlas: "1.5.0" },
		ssh_remove: null,
		projects_add_remote: null,
	},
	setup: loadComputers,
});
