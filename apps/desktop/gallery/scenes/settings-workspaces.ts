import hygiene from "#lib/__fixtures__/hygiene-report.json";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";
import WorkspaceSettings from "#lib/components/WorkspaceSettings.svelte";

// A custom prefix and the idle clean-up: each shows one more row once the settings arrive.
const settings: Record<string, unknown> = { branchPrefix: "custom", autoCleanup: "idle" };

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: WorkspaceSettings },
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
