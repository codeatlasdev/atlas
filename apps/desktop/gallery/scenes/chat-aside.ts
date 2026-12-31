import menus from "#lib/__fixtures__/chat-commands.json";
import diff from "#lib/__fixtures__/git-diff.json";
import status from "#lib/__fixtures__/git-status.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

/** `/btw` while the agent works: the exchange over the box, one answer whole and the next being written. */
const line = (seq: number, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "c1",
	gen: 1,
	seq,
	turn: "a",
	ts: Math.floor(Date.now() / 1000) - 60 + seq,
	event,
	...extra,
});
const aside = (id: string, question: string, over: Record<string, unknown>) => ({
	id,
	topic: "q1",
	question,
	answer: "",
	state: "done",
	asked_ms: 1,
	...over,
});
const hostd: Record<string, unknown> = {
	chat_open: {
		conversation: "c1",
		agent: "claude",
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
			aside: true,
		},
		options: { model: "opus", effort: "high", mode: "default", modes: ["default", "plan"] },
		queue: { items: [], paused: false },
		draft: null,
		asks: [],
		asides: [
			aside("q0", "Which test covers the cart?", { topic: "q0", answer: "`src/cart.test.ts`." }),
			aside("q1", "Why is the total a float here?", {
				answer:
					"Because `priceOf` divides the cents by 100 before the sum. Two reasons it stays wrong:\n\n1. `0.1 + 0.2` is not `0.3` in a float.\n2. The rounding happens **after** the discount, in `src/checkout/invoice/roundTheTotalOfTheCart.ts`.",
			}),
			aside("q2", "Is the invoice wrong too?", {
				state: "running",
				answer: "No: the invoice reads the cents from the database and never divides them, so",
			}),
		],
	},
	chat_since: {
		gen: 1,
		seq: 4,
		events: [
			line(
				1,
				{ type: "phase", phase: "running" },
				{ prompt: { client_id: "a", text: "Add the coupon field to the cart" } },
			),
			line(2, { type: "tool_started", call_id: "t1", tool: "Edit", summary: "src/cart.ts" }),
			line(3, {
				type: "tool_ended",
				call_id: "t1",
				tool: "Edit",
				ok: true,
				ms: 40,
				files: [{ path: "src/cart.ts", op: "edited", added: 12, removed: 2 }],
			}),
			line(4, { type: "tool_started", call_id: "t2", tool: "Bash", summary: "bun test src/cart" }),
		],
	},
	chat_models: {
		engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus", efforts: ["low", "high"] }] } },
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
		agent_mail: [],
		agent_names: [],
		agent_quiet: false,
		...backend,
		git_files: [],
		git_status: status,
		git_diff: diff,
		host_call: ({ cmd }: { cmd: string }) => hostd[cmd] ?? {},
	},
	setup: loadProjects,
	/** A press on the line that says an answer is being written. */
	open: async () => {
		for (let tries = 0; tries < 300; tries++) {
			const news = document.querySelector<HTMLElement>("button.news");
			if (news) return news.click();
			if (document.querySelector(".sheet")) return;
			await new Promise((next) => setTimeout(next, 20));
		}
	},
	frame: "frame-chat",
});
