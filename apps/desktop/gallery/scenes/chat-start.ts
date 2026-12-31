import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { scene } from "../scene.ts";
import { chatSessions } from "../sessions.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** An empty chat of a project with sessions: what the folder says, and the last ones to go on with. */
export default scene({
	component: () => Promise.resolve({ default: ChatTab }),
	props: {
		tab: {
			id: "t1",
			worktreeId: "shop",
			groupId: "g",
			kind: "chat",
			conversation: "c2",
			agent: "omp",
			label: "omp",
		},
	},
	backend: {
		agent_mail: [],
		agent_names: [],
		agent_quiet: false,
		...backend,
		git_files: [],
		git_status: {
			branch: "main",
			upstream: null,
			ab: null,
			entries: [
				{ path: "src/cart.ts", x: ".", y: "M" },
				{ path: "node_modules", x: "!", y: "!" },
			],
		},
		git_run: { code: 0, stdout: "", stderr: "" },
		git_diff: { files: [], base: null },
		worktree_create: { creation_id: "k" },
		host_call: hostd({
			chat_open: {
				conversation: "c2",
				agent: "omp",
				cwd: "/projects/shop",
				running: false,
				released: false,
				capabilities: { steer: true, models: true, effort: true, modes: false, images: true, terminal: true },
				options: { model: "opus" },
				queue: { items: [], paused: false },
				draft: null,
				asks: [],
			},
			chat_since: { gen: 1, seq: 0, events: [] },
			chat_models: { engines: { omp: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_draft: {},
			chat_commands: menus.omp,
			chat_sessions: chatSessions,
			chat_send: { state: "accepted", queued: false },
			chat_release: { session_id: null, argv: ["omp"], cwd: "/projects/shop" },
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: loadProjects,
	frame: "frame-chat",
});
