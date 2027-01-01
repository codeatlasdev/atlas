import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { openHelper } from "../helper.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** One helper opened: its task, its steps, and the others beside it. */
const line = (seq: number, turn: string, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "h-helper",
	gen: 1,
	seq,
	turn,
	ts: Math.floor(Date.now() / 1000) - 240 + seq,
	event,
	...extra,
});
const helper = (seq: number, name: string, title: string, extra = {}) =>
	line(seq, "a", {
		type: "child",
		id: name,
		kind: "subagent",
		name,
		title,
		brief: `${title}\n\nWork only in game/${name.toLowerCase()}. Keep the tests green and say what you changed.`,
		state: "running",
		...extra,
	});
const events = [
	line(
		1,
		"a",
		{ type: "phase", phase: "running" },
		{
			prompt: {
				client_id: "a",
				text: "Finish the merge and port the new level",
			},
		},
	),
	line(2, "a", {
		type: "message",
		id: "m1",
		text: "I split it between four helpers.",
		last: false,
		truncated: false,
	}),
	helper(3, "SoundAndTools", "Port the sound engine and the tools that build it"),
	helper(4, "Screens", "Draw every screen of the new level"),
	helper(5, "StoryCore", "Move the story to the new format"),
	helper(6, "World", "Merge the map of Luan with ours, losing nothing", {
		state: "done",
		result: "The two maps are one: 84 tests pass.",
	}),
	line(7, "a", {
		type: "tool_started",
		call_id: "s1",
		tool: "read",
		summary: "game/screens/menu.ts",
		parent: "Screens",
	}),
	line(8, "a", {
		type: "tool_ended",
		call_id: "s1",
		tool: "read",
		ok: true,
		ms: 40,
		parent: "Screens",
	}),
	line(9, "a", {
		type: "message",
		id: "s2",
		text: "The menu is drawn. The map is next.",
		last: false,
		truncated: false,
		parent: "Screens",
	}),
	line(10, "a", {
		type: "tool_started",
		call_id: "s3",
		tool: "bash",
		summary: "bun test game/screens",
		parent: "Screens",
	}),
];

export default scene({
	component: () => Promise.resolve({ default: ChatTab }),
	props: {
		tab: {
			id: "t1",
			worktreeId: "shop",
			kind: "chat",
			conversation: "h-helper",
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
		git_status: { branch: "main", upstream: null, ab: null, entries: [] },
		git_diff: { files: [], base: null },
		path_locate: { root: "/projects/shop", standalone: true },
		host_call: hostd({
			chat_open: {
				conversation: "h-helper",
				agent: "omp",
				cwd: "/projects/shop",
				running: true,
				released: false,
				capabilities: {
					steer: true,
					models: true,
					effort: true,
					modes: true,
					images: true,
					terminal: true,
					helpers: "direct",
				},
				options: { model: "opus", mode: "default", modes: ["default", "plan"] },
				queue: { items: [], paused: false },
				draft: null,
				asks: [],
			},
			chat_since: { gen: 1, seq: 10, events },
			chat_models: {
				engines: {
					omp: { status: "ok", models: [{ id: "opus", label: "Opus" }] },
				},
			},
			chat_draft: {},
			chat_commands: menus.claude,
			chat_sessions: { sessions: [], more: false },
			chat_send: { state: "accepted", queued: false },
			chat_steer: {},
			chat_tell: { state: "read" },
			chat_stop: {},
			chat_release: { session_id: null, argv: ["omp"], cwd: "/projects/shop" },
		}),
	},
	setup: loadProjects,
	open: () => openHelper(1),
	frame: "frame-chat",
});
