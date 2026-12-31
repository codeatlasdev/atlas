import { ws } from "#lib/stores/workspace.svelte.ts";
import { scene } from "../scene.ts";
import { loadProjects } from "./common.ts";
import tabs from "./tabs.ts";

/** One window per project: two terminals of the main checkout and one of a worktree, told apart by its branch mark. */
export default scene({
	...tabs,
	backend: { ...tabs.backend, agent_mail: [], agent_quiet: false, agent_names: [] },
	setup: async () => {
		await loadProjects();
		ws.openTab("shop", { kind: "terminal", label: "vim", pty: "p1" });
		ws.openTab("shop-cart", { kind: "terminal", label: "claude", agent: "claude", pty: "p2" });
		ws.openTab("shop-cart", { kind: "terminal", label: "vim", pty: "p3" });
	},
});
