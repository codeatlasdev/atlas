import { saveDraft } from "#lib/chat/draft.ts";
import NewChat from "#lib/projectChat/NewChat.svelte";
import { draftOf } from "#lib/projectChat/where.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { scene } from "../scene.ts";
import { chatSessions } from "../sessions.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** A project with nothing open: one question, one box, and the last conversations to go on with. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: NewChat, worktreeId: "shop", agent: "claude" },
	backend: {
		...backend,
		git_files: [],
		git_status: { branch: "main", upstream: null, ab: null, entries: [] },
		worktree_create: { creation_id: "k" },
		host_call: hostd({
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_sessions: chatSessions,
			chat_open: {
				conversation: "c9",
				agent: "claude",
				cwd: "/projects/shop",
				running: false,
				released: false,
				capabilities: {},
				options: {},
				queue: { items: [], paused: false },
				draft: null,
				asks: [],
			},
			chat_since: { gen: 1, seq: 0, events: [] },
			chat_send: { state: "accepted", queued: false },
			chat_draft: {},
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: async () => {
		await loadProjects();
		store.selected = "shop";
		saveDraft(draftOf("shop"), { text: "", images: [] });
	},
	frame: "frame-chat",
});
