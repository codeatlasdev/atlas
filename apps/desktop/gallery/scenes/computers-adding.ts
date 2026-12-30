import ComputersPage from "#lib/place/ComputersPage.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** Adding a computer that fails, in the dialog of "Add". */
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
	},
	setup: async () => {
		await withTeam.setup?.();
		await loadComputers();
		const [{ page }, { addFailure }] = await Promise.all([
			import("#lib/place/MyComputers.svelte"),
			import("#lib/computers/view.ts"),
		]);
		page.adding = {
			target: "deploy@build-box.internal",
			done: ["reach"],
			now: "install",
			failed: addFailure({ code: "computer.ssh" }, "deploy@build-box.internal"),
		};
	},
	open: () => void import("#lib/place/MyComputers.svelte").then(({ page }) => (page.addOpen = true)),
});
