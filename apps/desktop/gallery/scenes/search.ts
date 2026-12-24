import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/search/SearchPanel.svelte"),
	props: { worktreeId: "shop" },
	backend: {
		...backend,
		// ripgrep's `--json` lines, base64 as hostd sends them.
		host_call: hostd({ exec: { code: 1, stdout: "", stderr: "", timed_out: false } }),
	},
	setup: loadProjects,
});
