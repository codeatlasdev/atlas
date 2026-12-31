/** The project header as the parent of what it opens: the bell's panel, the menus, the tooltips (#1531). */
import { store } from "#lib/stores/projects.svelte.ts";
import ProjectHeader from "../../src/routes/(app)/ProjectHeader.svelte";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects, projects } from "./common.ts";

export default scene({
	component: () => import("../InProject.svelte"),
	// With profiles, Start has a menu beside it.
	props: {
		part: ProjectHeader,
		p: { ...projects[0], profiles: ["full", "api"] },
	},
	backend: {
		...backend,
		// A service, so Start can be pressed.
		project_config: {
			...backend.project_config,
			services: [
				{
					name: "api",
					kind: "api",
					enabled: true,
					port: 3000,
					hostname: null,
					url: null,
					depends_on: [],
				},
			],
		},
		project_save_config: null,
		stack_start: null,
		host_call: hostd({ fs_read: { data: "", truncated: false } }),
	},
	setup: async () => {
		await loadProjects();
		store.selected = "shop";
	},
});
