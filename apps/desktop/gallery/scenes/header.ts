/** The project header as the parent of what it opens: the bell's panel, the menus, the tooltips (#1531). */
import { store } from "#lib/stores/projects.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects, projects } from "./common.ts";

export default scene({
	component: () => import("../../src/routes/(app)/ProjectHeader.svelte"),
	props: { p: projects[0] },
	backend: {
		...backend,
		project_save_config: null,
		stack_start: null,
		host_call: hostd({ fs_read: { data: "", truncated: false } }),
	},
	setup: async () => {
		await loadProjects();
		store.selected = "shop";
	},
});
