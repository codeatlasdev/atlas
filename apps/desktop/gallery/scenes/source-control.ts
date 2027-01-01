import SourceControl from "#lib/components/SourceControl.svelte";
import status from "#lib/__fixtures__/git-status.json";
import branches from "#lib/__fixtures__/git-branches.json";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** The Changes panel of a worktree with work to commit. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: SourceControl, worktreeId: "shop" },
	backend: {
		...backend,
		git_status: { ...status, base: "origin/main" },
		git_branches: branches,
		git_refs: [],
		commit_msg_provider: { state: "ready", agent: "omp" },
		host_silent: false,
		commit_msg_generate: "r1",
		commit_msg_cancel: null,
		git_run: { code: 0, stdout: "", stderr: "" },
		host_call: hostd({ exec: { code: 0, stdout: "", stderr: "", timed_out: false } }),
	},
	setup: async () => {
		await loadProjects();
		const { store } = await import("#lib/stores/projects.svelte.ts");
		store.selected = "shop";
	},
});
