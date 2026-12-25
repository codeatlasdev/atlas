import { invoke } from "@tauri-apps/api/core";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

const FILE = `services:
  web:
    image: nginx:1.27
    ports:
      - "8080:80"
    volumes:
      - ./site:/usr/share/nginx/html
    environment:
      - DEBUG=1
`;

export default scene({
	component: () => import("#lib/viewers/rich/ComposeView.svelte"),
	props: (derive) => ({
		ctx: {
			path: "compose.yaml",
			text: derive.text(FILE),
			size: FILE.length,
			worktreeId: "shop",
			root: "/projects/shop",
			toSource: () => void invoke("gallery:toSource"),
		},
	}),
	// "Up" and "Status" open a terminal.
	backend: { ...backend, host_call: hostd({ pty_create: { pty: "p1" } }) },
	setup: loadProjects,
});
