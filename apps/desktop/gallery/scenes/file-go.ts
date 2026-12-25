import { invoke } from "@tauri-apps/api/core";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

const FILE = `module example.com/shop

go 1.24

require (
	golang.org/x/sync v0.10.0
)

replace example.com/kit => ../kit
`;

export default scene({
	component: () => import("#lib/viewers/rich/PackageView.svelte"),
	props: (derive) => ({
		ctx: {
			path: "go.mod",
			text: derive.text(FILE),
			size: FILE.length,
			worktreeId: "shop",
			root: "/projects/shop",
			toSource: () => void invoke("gallery:toSource"),
		},
	}),
	backend: {
		...backend,
		host_call: hostd({
			fs_list: { entries: [] },
			fs_read: { data: "", truncated: false },
			exec: { code: 1, stdout: "", stderr: "", timed_out: false },
		}),
	},
	setup: loadProjects,
});
