import diff from "#lib/__fixtures__/git-diff.json";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/components/DiffView.svelte"),
	props: { worktreeId: "shop", mode: "working", focused: true },
	backend: {
		...backend,
		git_diff: diff,
		git_run: { code: 0, stdout: "9b0d4e7 Read the port from the environment\n", stderr: "" },
	},
	setup: loadProjects,
});
