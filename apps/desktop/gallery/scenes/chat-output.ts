import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** What two engines print for a command of their own: Markdown with a table, and columns wider than a narrow pane. */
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
const turn = (n: number, text: string, printed: string) => {
	const at = (seq: number, event: Record<string, unknown>, extra = {}) =>
		line(n * 3 + seq, event, { turn: `t${n}`, ...extra });
	return [
		at(1, { type: "phase", phase: "running" }, { prompt: { client_id: `t${n}`, text } }),
		at(2, { type: "notice", code: "command_output", params: { text: printed } }),
		at(3, { type: "phase", phase: "done" }),
	];
};
const events = [
	...turn(
		0,
		"/context",
		"## Context Usage\n\n**Model:** claude-opus-5-6  \n**Tokens:** 2.2k / 400k (1%)\n\n### Estimated usage by category\n\n| Category | Tokens | Percentage |\n|----------|--------|------------|\n| System prompt | 10 | 0.0% |\n| System tools | 1 | 0.0% |\n| Skills | 2.1k | 0.5% |\n| Messages | 2 | 0.0% |\n| Free space | 364.8k | 91.2% |\n| Autocompact buffer | 33k | 8.3% |\n\n### Skills\n\n| Skill | Source | Tokens |\n|-------|--------|--------|\n| dataviz | Built-in | ~480 |\n| update-config | Built-in | ~240 |\n| keybindings-help | Built-in | ~80 |\n| code-review | Built-in | ~360 |\n| simplify | Built-in | ~60 |\n| fewer-permission-prompts | Built-in | ~60 |\n| loop | Built-in | ~120 |\n| claude-api | Built-in | ~400 |\n| workflow-authoring | Built-in | ~80 |\n| run | Built-in | ~120 |\n| plugin-authoring | Built-in | ~90 |\n| init | Built-in | ~20 |",
	),
	...turn(
		1,
		"/context",
		"Context window: 1000000 tokens (2% used)\n  System prompt    [░░░░░░░░░░░░░░░░░░░░░░░░] 0%  4815 tokens\n  System tools     [░░░░░░░░░░░░░░░░░░░░░░░░] 1%  10259 tokens\n  Auto-compact buf [███████░░░░░░░░░░░░░░░░░] 31%  310000 tokens\n  Free             [████████████████░░░░░░░░] 67%  669199 tokens  the longest line of a real terminal does not break its columns here",
	),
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
			entries: [],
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
			chat_since: { gen: 1, seq: 6, events },
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_draft: {},
			chat_commands: menus.claude,
			chat_sessions: { sessions: [], more: false },
			chat_send: { state: "accepted", queued: false },
			chat_release: { session_id: null, argv: ["claude"], cwd: "/projects/shop" },
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: loadProjects,
	frame: "frame-chat",
});
