import { ws } from "#lib/stores/workspace.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

export default scene({
	component: () => import("../TabStrip.svelte"),
	props: { id: "shop" },
	backend: {
		...backend,
		host_call: hostd({
			pty_kill: null,
			pty_attach: { cols: 80, rows: 24, title: "vim", exited: null },
			pty_detach: null,
			pty_resize: null,
			pty_write: null,
			pty_info: { argv: ["/bin/zsh"], fg: { pid: 1, name: "vim" }, cwd_now: null },
			// Asked before a tab closes: vim would be lost, so the question comes up.
			pty_running: {
				loses: true,
				known: true,
				name: "vim",
				busy: false,
				helpers: 0,
				commands: [],
				command_count: 0,
			},
			fs_list: { entries: [] },
			chat_sessions: { sessions: [], more: false },
		}),
	},
	// A terminal with a program in it: closing its tab would kill that.
	setup: async () => {
		await loadProjects();
		ws.openTab("shop", { kind: "terminal", label: "vim", pty: "p1" });
	},
});
