import menus from "#lib/__fixtures__/chat-commands.json";
import diff from "#lib/__fixtures__/git-diff.json";
import status from "#lib/__fixtures__/git-status.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { computerBackend, mail } from "../computers.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

/** A project conversation as hostd keeps it: one turn done, one waiting for the person's yes. */
/** The messages of this conversation and of the agents it spoke with, within its turns. */
const talk = mail.map((x, i) => ({ ...x, at: Date.now() - 55_000 + i * 6000 }));

const line = (seq: number, turn: string, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "c1",
	gen: 1,
	seq,
	turn,
	ts: Math.floor(Date.now() / 1000) - 60 + seq,
	event,
	...extra,
});
const events = [
	line(
		1,
		"a",
		{ type: "phase", phase: "running" },
		{ prompt: { client_id: "a", text: "Add the coupon field to the cart" } },
	),
	line(2, "a", { type: "tool_started", call_id: "t1", tool: "Edit", summary: "src/cart.ts" }),
	line(3, "a", {
		type: "tool_ended",
		call_id: "t1",
		tool: "Edit",
		ok: true,
		ms: 40,
		files: [{ path: "src/cart.ts", op: "edited", added: 12, removed: 2 }],
	}),
	line(4, "a", {
		type: "message",
		id: "m1",
		text: "The cart now takes a coupon.",
		last: true,
		truncated: false,
	}),
	line(5, "a", { type: "phase", phase: "done" }),
	line(6, "b", { type: "phase", phase: "running" }, { prompt: { client_id: "b", text: "Run the tests" } }),
	line(
		7,
		"b",
		{ type: "approval_held", req: "r1", tool: "Bash", expires_at: 0 },
		{
			ask: {
				id: "r1",
				kind: "approval",
				tool: "Bash",
				title: "Run the tests of the cart",
				input: { command: "bun test src/cart" },
				always: true,
			},
		},
	),
	line(8, "b", { type: "phase", phase: "waiting", on: "call" }),
];

const hostd: Record<string, unknown> = {
	chat_open: {
		conversation: "c1",
		agent: "claude",
		cwd: "/projects/shop",
		running: true,
		released: false,
		capabilities: { steer: true, models: true, effort: true, modes: true, images: true, terminal: true },
		options: { model: "opus", effort: "high", mode: "default", modes: ["default", "plan"] },
		queue: { items: [{ client_id: "q1", text: "Then open a pull request" }], paused: false },
		draft: null,
		asks: [],
	},
	chat_since: { gen: 1, seq: 8, events },
	chat_models: {
		engines: {
			claude: { status: "ok", models: [{ id: "opus", label: "Opus", efforts: ["low", "medium", "high"] }] },
			codex: { status: "missing" },
			omp: { status: "loading" },
		},
	},
	chat_draft: {},
	chat_commands: menus.claude,
};

export default scene({
	component: () => Promise.resolve({ default: ChatTab }),
	props: {
		tab: {
			id: "t1",
			worktreeId: "shop",
			kind: "chat",
			conversation: "c1",
			agent: "claude",
			label: "Claude Code",
		},
	},
	backend: {
		...backend,
		...computerBackend,
		agent_mail: talk,
		git_files: [],
		git_status: status,
		git_diff: diff,
		agent_bind: null,
		agent_command: { argv: ["claude"], env: {}, label: "Claude Code" },
		host_call: ({ cmd }: { cmd: string }) => hostd[cmd] ?? {},
	},
	setup: loadProjects,
	frame: "frame-chat",
});
