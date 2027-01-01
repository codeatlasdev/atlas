import { scene } from "../scene.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { backend, hostd, loadProjects, registerCommands } from "./common.ts";

const agent = (id: string, label: string) => ({
	id,
	label,
	installed: true,
	path: `/usr/bin/${id}`,
	version: "1.0",
	custom: false,
	chat: true,
});
const chat = (conversation: string, id: string, hours: number) => ({
	conversation,
	agent: id,
	session_id: null,
	title: id === "omp" ? "Fix the cart total" : "Migrate the invoices table",
	cwd: "/projects/shop",
	updated_ms: Date.now() - hours * 3_600_000,
});

/** The "+" of the tab strip with three agents installed: one chat and one terminal, both of the default agent. */
export default scene({
	component: () => import("../TabStrip.svelte"),
	props: { id: "shop" },
	backend: {
		...backend,
		agent_list: [agent("claude", "Claude Code"), agent("codex", "Codex"), agent("omp", "omp")],
		agent_command: { argv: ["omp"], env: {}, label: "omp" },
		agent_bind: null,
		// "New chat" opens the screen that asks.
		git_files: [],
		git_status: { branch: "main", upstream: null, ab: null, entries: [] },
		worktree_create: { creation_id: "k" },
		host_call: hostd({
			pty_create: { pty: "p2" },
			pty_attach: { cols: 80, rows: 24, title: "zsh", exited: null },
			pty_detach: null,
			pty_kill: null,
			pty_close: null,
			pty_running: {
				loses: false,
				known: true,
				name: "zsh",
				busy: false,
				helpers: 0,
				commands: [],
				command_count: 0,
			},
			pty_resize: null,
			pty_info: { argv: ["/bin/zsh"], fg: null, cwd_now: null },
			fs_list: { entries: [] },
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			exec: { code: 1, stdout: "", stderr: "" },
			chat_open: { conversation: "c3", agent: "omp", turns: [], seq: 0 },
			chat_sessions: { sessions: [chat("c1", "omp", 2), chat("c2", "claude", 26)], more: false },
		}),
	},
	setup: async () => {
		await Promise.all([loadProjects(), agents.refresh(), registerCommands()]);
		ws.openTab("shop", { kind: "terminal", label: "zsh", pty: "p1" });
	},
	open: () => document.querySelector<HTMLElement>(".plus")?.click(),
});
