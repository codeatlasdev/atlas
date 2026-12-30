import { agents } from "#lib/stores/agents.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { computerBackend, loadComputers, placed } from "../computers.ts";
import { scene } from "../scene.ts";

/** `New worktree` with the computer chosen last time away: it stays chosen and says why. */
export default scene({
	component: () => import("#lib/components/NewWorktreeDialog.svelte"),
	backend: {
		...computerBackend,
		projects_list: placed,
		settings_get: { runOn: { computer: { shop: "n-win" }, same: {} } },
		agent_list: [{ id: "omp", label: "omp", installed: true }],
		git_refs: ["main", "origin/main"],
		worktree_create: { creation_id: "c1" },
	},
	setup: () => Promise.all([loadComputers(), agents.refresh()]),
	open: () => (worktrees.newDialog = { open: true, repoId: "shop" }),
});
