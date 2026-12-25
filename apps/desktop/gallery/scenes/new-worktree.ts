import { agents } from "#lib/stores/agents.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/components/NewWorktreeDialog.svelte"),
	backend: {
		...backend,
		agent_list: [{ id: "omp", label: "omp", installed: true }],
		git_refs: ["main", "origin/main"],
		worktree_create: { creation_id: "c1" },
	},
	setup: () => Promise.all([loadProjects(), agents.refresh()]),
	open: () => (worktrees.newDialog.open = true),
});
