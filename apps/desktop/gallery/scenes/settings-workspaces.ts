import hygiene from "#lib/__fixtures__/hygiene-report.json";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

const settings: Record<string, unknown> = {};

export default scene({
	component: () => import("#lib/components/WorkspaceSettings.svelte"),
	backend: {
		...backend,
		settings_get: () => settings,
		settings_patch: ({ patch }: { patch: Record<string, unknown> }) => Object.assign(settings, patch),
		worktree_stats: {
			kb: 2_048_000,
			dirty: true,
			ahead: 1,
			behind: 0,
			base: "main",
			last_commit: 1_760_000_000,
		},
		worktree_remove: { preserved_branch: null },
		hygiene_report: hygiene,
	},
	setup: loadProjects,
});
