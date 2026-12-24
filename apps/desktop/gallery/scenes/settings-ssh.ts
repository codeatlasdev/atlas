import hosts from "#lib/__fixtures__/ssh-hosts.json";
import status from "#lib/__fixtures__/ssh-status.json";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/components/SshSettings.svelte"),
	backend: {
		...backend,
		settings_get: { sshHosts: [{ alias: "prod" }] },
		ssh_config_hosts: hosts.map((h) => h.alias),
		ssh_status: { prod: status.connected },
		ssh_test: { home: "/home/deploy", arch: "x86_64", os: "linux", atlas: "1.5.0" },
		ssh_remove: null,
		ssh_add: null,
		projects_add_remote: null,
	},
	setup: loadProjects,
});
