/** The project's page section of worktrees, with the copies a scene names. */
import { crowd, crowdBackend } from "./crowd.ts";
import { loadProjects } from "./scenes/common.ts";

const [shop, ...copies] = crowd;

export function worktreesScene(
	linked: { id: string; branch: string | null }[],
	risk: (id: string) => string | null = () => null,
) {
	return {
		component: () => import("./InProject.svelte"),
		backend: {
			...crowdBackend,
			projects_list: [shop!, ...linked],
			worktree_risk: ({ id }: { id: string }) => ({ kept: risk(id) }),
		},
		setup: async () => {
			await loadProjects();
			const { store } = await import("#lib/stores/projects.svelte.ts");
			store.selected = "shop";
			const { ws } = await import("#lib/stores/workspace.svelte.ts");
			ws.view = "project";
			const now = Date.now();
			ws.doc.worktrees.forEach((w, i) => (w.lastActivityAt = now - i * 7_200_000));
		},
	};
}

export { copies, shop };
