import { emit } from "@tauri-apps/api/event";
import { discovery } from "#lib/stores/discovery.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

const found = (name: string) => ({
	t: "found",
	path: `/projects/${name}`,
	root: "/projects",
	name,
	services: 2,
	error: null,
	branch: "main",
	remote: null,
	last_commit: 1_760_000_000,
});

export default scene({
	component: () => import("#lib/components/sidebar/DiscoverDialog.svelte"),
	backend: {
		...backend,
		projects_discover: async () => {
			await emit("discover://event", found("billing"));
			await emit("discover://event", found("docs"));
			return { roots: ["/projects"], dirs: 12, unreadable: 0, elapsed_ms: 40, cancelled: false };
		},
		projects_add: { id: "billing", root: "/projects/billing", name: "billing" },
		project_probe: {
			picked: "/projects/billing",
			root: "/projects/billing",
			name: "billing",
			existing: null,
		},
		projects_discover_cancel: null,
	},
	setup: loadProjects,
	open: () => void discovery.show(),
});
