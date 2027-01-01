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
			// As hostd answers: each engine with the person's own settings of it.
			chat_models: {
				engines: {
					claude: {
						status: "ok",
						models: [
							{ id: "default", label: "Default (recommended)", resolved: "claude-opus-5-6" },
							{
								id: "opus",
								label: "Opus 5.6",
								resolved: "claude-opus-5-6",
								efforts: ["low", "medium", "high"],
							},
							{ id: "haiku", label: "Haiku 5.5", resolved: "claude-haiku-5-5" },
						],
						modes: ["manual", "acceptEdits", "plan", "bypassPermissions"],
						default: { model: "claude-opus-5-6", effort: null, mode: "manual" },
					},
					omp: {
						status: "ok",
						models: [
							{ id: "r/cc/claude-haiku-5-5", label: "Claude Haiku 5.5", roles: ["smol", "commit"] },
							{
								id: "r/cc/claude-opus-5-6",
								label: "Claude Opus 5.6",
								roles: ["default", "slow"],
								efforts: ["auto", "low", "medium", "high"],
							},
							{ id: "r/cc/claude-fable-5-2", label: "Claude Fable 5.2", roles: ["plan"] },
							{ id: "r/gpt-6", label: "GPT-6" },
						],
						modes: ["manual", "acceptEdits", "bypassPermissions"],
						default: { model: "r/cc/claude-opus-5-6", effort: "medium", mode: "bypassPermissions" },
					},
				},
			},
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
