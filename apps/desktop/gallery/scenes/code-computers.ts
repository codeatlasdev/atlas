import ComputersSettings from "#lib/components/ComputersSettings.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

/** Sharing this computer with a short code, while the other one's code is typed. */
export default scene({
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: ComputersSettings },
	backend: { ...computerBackend, ssh_config_hosts: [], ssh_status: {} },
	setup: async () => {
		await loadComputers();
		const { page } = await import("#lib/components/ComputersSettings.svelte");
		page.share = { ...computerBackend.computer_share, short_code: "K7QF2-M9XTP" };
		page.target = "w3hd2 8rknp";
	},
});
