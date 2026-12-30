import ComputersPage from "#lib/place/ComputersPage.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";
import { withTeam } from "../place.ts";

/** Showing the short code of this computer. */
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
		const { page } = await import("#lib/place/MyComputers.svelte");
		page.share = { ...computerBackend.computer_share, short_code: "K7QF2-M9XTP" };
	},
	open: () => void import("#lib/place/MyComputers.svelte").then(({ page }) => (page.codeOpen = true)),
});
