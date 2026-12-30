import ComputersSettings from "#lib/components/ComputersSettings.svelte";
import { all, computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

export default scene({
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: ComputersSettings },
	backend: {
		...computerBackend,
		computers_list: [{ ...all[0], agents: 0 }],
		computer_access: [],
		ssh_config_hosts: [],
		ssh_status: {},
	},
	setup: loadComputers,
});
