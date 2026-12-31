import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { saveDraft } from "#lib/chat/draft.ts";
import { writeInBox } from "../box.ts";
import { chatSessions } from "../sessions.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** `@` alone: everything there is to point at, in sections, with how each server stands. */
const line = (seq: number, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "c2",
	gen: 1,
	seq,
	turn: "a",
	ts: Math.floor(Date.now() / 1000) - 600 + seq,
	event,
	...extra,
});
const events = [
	line(
		1,
		{ type: "phase", phase: "running" },
		{ prompt: { client_id: "a", text: "What does the cart do with a coupon?" } },
	),
	line(2, { type: "message", id: "m1", text: "It takes one per order.", last: true, truncated: false }),
	line(3, { type: "phase", phase: "done" }),
];
const entry = (path: string, x: string) => ({ path, x, y: " " });
const sessions = {
	...chatSessions,
	sessions: chatSessions.sessions.map((s) => ({ ...s, mark: `@session:${s.session_id}` })),
};
const servers = [
	{ name: "atlas", state: "on", tools: 31 },
	{ name: "plugin:figma:figma", state: "sign_in" },
	{ name: "invoices", state: "starting" },
	{
		name: "warehouse",
		state: "failed",
		why: "Connection closed before the server answered its first request",
	},
];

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
		git_files: [
			"src/cart/cart.ts",
			"src/cart/cart.test.ts",
			"src/lib/components/checkout/CartSummaryWithDiscounts.svelte",
			"docs/cart.md",
			"README.md",
		],
		git_status: {
			branch: "main",
			upstream: null,
			ab: null,
			entries: [entry("src/cart/cart.ts", "M"), entry("docs/cart.md", "?")],
		},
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
			chat_since: { gen: 1, seq: 3, events },
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_draft: {},
			chat_commands: { ...menus.claude, servers },
			chat_sessions: sessions,
			chat_send: { state: "accepted", queued: false },
			chat_release: { session_id: null, argv: ["claude"], cwd: "/projects/shop" },
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: async () => {
		await loadProjects();
		saveDraft("c2", { text: "@", images: [] });
	},
	/** The list belongs to the word being written: the box has the keys. */
	open: () => void writeInBox(),
	frame: "frame-chat",
});
