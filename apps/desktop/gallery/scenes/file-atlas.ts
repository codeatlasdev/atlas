import { invoke } from "@tauri-apps/api/core";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

const FILE = `name: shop
env_files:
  - .env
services:
  web:
    command: bun dev
    port: 3000
actions:
  - name: seed
    command: bun run seed
`;

export default scene({
	component: () => import("#lib/viewers/rich/AtlasView.svelte"),
	props: (derive) => ({
		ctx: {
			path: "atlas.yaml",
			text: derive.text(FILE),
			size: FILE.length,
			worktreeId: "shop",
			root: "/projects/shop",
			toSource: () => void invoke("gallery:toSource"),
		},
	}),
	backend: { ...backend, config_validate: [] },
	setup: loadProjects,
});
