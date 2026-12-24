import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";
import status from "#lib/__fixtures__/git-status.json";

export default scene({
	component: () => import("#lib/components/Explorer.svelte"),
	props: { worktreeId: "shop" },
	backend: {
		...backend,
		git_status: status,
		host_call: hostd({
			fs_list: {
				entries: [
					{ name: "src", kind: "dir", size: 0, mtime: 1_760_000_000 },
					{ name: "README.md", kind: "file", size: 1200, mtime: 1_760_000_000 },
				],
			},
			fs_read: { data: "", truncated: false },
			fs_watch: null,
			fs_unwatch: null,
		}),
	},
	setup: loadProjects,
});
