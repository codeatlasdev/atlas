import menus from "#lib/__fixtures__/chat-commands.json";
import diff from "#lib/__fixtures__/git-diff.json";
import status from "#lib/__fixtures__/git-status.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { saveDraft } from "#lib/chat/draft.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

/** Said while the agent works: one it got, one on its way to it, two that wait for the end of the answer. */
const line = (seq: number, turn: string, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "c-queue",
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
		{ prompt: { client_id: "a", text: "Add a discount coupon to the cart and open a pull request" } },
	),
	line(2, "a", { type: "tool_started", call_id: "t1", tool: "Read", summary: "src/cart.ts" }),
	line(3, "a", { type: "tool_ended", call_id: "t1", tool: "Read", ok: true, ms: 40 }),
	line(4, "a", {
		type: "message",
		id: "m1",
		text: "I'll add the field first.",
		last: false,
		truncated: false,
	}),
	line(
		5,
		"a",
		{ type: "phase", phase: "running" },
		{ prompt: { client_id: "s1", text: "Use pnpm, not npm.", steer: true } },
	),
	line(6, "a", { type: "tool_started", call_id: "t2", tool: "Edit", summary: "src/coupon.ts" }),
];
const queue = {
	items: [
		{ client_id: "s2", text: "And keep the old total on the receipt" },
		{ client_id: "q1", text: "Then update the changelog" },
		{ client_id: "q2", text: "Open the pull request when the tests pass" },
	],
	steering: ["s2"],
	paused: false,
};

const hostd: Record<string, unknown> = {
	chat_open: {
		conversation: "c-queue",
		agent: "claude",
		cwd: "/projects/shop",
		running: true,
		released: false,
		capabilities: { steer: true, models: true, effort: true, modes: true, images: true, terminal: true },
		options: { model: "opus", effort: "high", mode: "default", modes: ["default", "plan"] },
		queue,
		draft: null,
		asks: [],
	},
	chat_since: { gen: 1, seq: 6, events },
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
			conversation: "c-queue",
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
		git_status: status,
		git_diff: diff,
		agent_bind: null,
		agent_command: { argv: ["claude"], env: {}, label: "Claude Code" },
		host_call: ({ cmd }: { cmd: string }) => hostd[cmd] ?? {},
	},
	setup: async () => {
		await loadProjects();
		saveDraft("c-queue", { text: "What about expired ones?", images: [] });
	},
	frame: "frame-chat",
});
