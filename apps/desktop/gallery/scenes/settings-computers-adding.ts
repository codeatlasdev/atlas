import ComputersSettings from "#lib/components/ComputersSettings.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

/** Sharing this computer while another one failed to be added. */
export default scene({
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: ComputersSettings },
	backend: { ...computerBackend, ssh_config_hosts: [], ssh_status: {} },
	setup: async () => {
		await loadComputers();
		const [{ page }, { addFailure }] = await Promise.all([
			import("#lib/components/ComputersSettings.svelte"),
			import("#lib/computers/view.ts"),
		]);
		page.share = computerBackend.computer_share;
		page.adding = {
			target: "deploy@build-box.internal",
			done: ["reach"],
			now: "install",
			failed: addFailure({ code: "computer.ssh" }, "deploy@build-box.internal"),
		};
	},
});
