import { store } from "#lib/stores/projects.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/components/Sidebar.svelte"),
	props: { onJump: () => {} },
	backend: { ...backend, host_call: hostd({}) },
	setup: async () => {
		await loadProjects();
		store.selected = "shop";
	},
});
