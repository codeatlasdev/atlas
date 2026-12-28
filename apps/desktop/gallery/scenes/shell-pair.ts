import { store } from "#lib/stores/projects.svelte.ts";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";
import { loadProjects } from "./common.ts";

/** The projects sidebar and the Crew sidebar side by side (docs/desktop.md "The shell"). */
export default scene({
	component: () => import("../ShellPair.svelte"),
	props: { onJump: () => {} },
	backend: crewBackend(crewOf(3), [], { fs_read: { data: "", truncated: false } }),
	setup: async () => {
		await loadProjects();
		store.loaded = true;
		store.selected = "shop";
		await bootCrew();
	},
});
