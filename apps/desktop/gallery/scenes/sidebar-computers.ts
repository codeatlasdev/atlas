import { store } from "#lib/stores/projects.svelte.ts";
import { computerBackend, loadComputers, placed } from "../computers.ts";
import { scene } from "../scene.ts";
import { hostd } from "./common.ts";

export default scene({
	component: () => import("#lib/components/Sidebar.svelte"),
	props: { onJump: () => {} },
	backend: {
		...computerBackend,
		projects_list: placed,
		host_call: hostd({ fs_read: { data: "", truncated: false } }),
	},
	setup: async () => {
		await loadComputers();
		store.selected = "shop";
	},
});
