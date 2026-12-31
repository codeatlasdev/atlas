import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { saveDraft } from "#lib/chat/draft.ts";
import { writeInBox } from "../box.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** `/` alone: everything Atlas and the engine offer, in sections, and what the row under the cursor is. */
export default scene({
	component: () => Promise.resolve({ default: ChatTab }),
	props: {
		tab: {
			id: "t1",
			worktreeId: "shop",
			kind: "chat",
			conversation: "c2",
			agent: "claude",
			label: "Claude Code",
		},
	},
	backend: {
		agent_mail: [],
		agent_names: [],
		agent_quiet: false,
		...backend,
		git_files: [],
		git_status: { branch: "main", upstream: null, ab: null, entries: [] },
		worktree_create: { creation_id: "k" },
		git_run: { code: 0, stdout: "", stderr: "" },
		git_diff: { files: [], base: null },
		host_call: hostd({
			chat_open: {
				conversation: "c2",
				agent: "claude",
				cwd: "/projects/shop",
				running: false,
				released: false,
				capabilities: { steer: true, models: true, effort: true, modes: true, images: true, terminal: true },
				options: { model: "opus", mode: "default", modes: ["default", "plan"] },
				queue: { items: [], paused: false },
				draft: null,
				asks: [],
			},
			chat_since: { gen: 1, seq: 0, events: [] },
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_draft: {},
			chat_commands: menus.claude,
			chat_sessions: { sessions: [], more: false },
			chat_send: { state: "accepted", queued: false },
			chat_release: { session_id: null, argv: ["claude"], cwd: "/projects/shop" },
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: async () => {
		await loadProjects();
		saveDraft("c2", { text: "/", images: [] });
	},
	/** The list belongs to the word being written: the box has the keys. */
	open: () => void writeInBox(),
	frame: "frame-chat",
});
