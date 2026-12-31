import { running, serverHome } from "../serverHome.ts";

/** Two held calls: one whose command the row shows whole, and one that is read in the chat before it is allowed. */
const held = (req: string, command: string) => ({
	req,
	tool_name: "Bash",
	tool_input: { command },
	pane_key: `crew:c1:${req}`,
});
const calls = [
	held("t-push", "git push origin feat/cart-total --force-with-lease"),
	held("t-clean", "rm -rf dist\nbun run build && bun run deploy"),
];
const now = Math.floor(Date.now() / 1000);

export default serverHome([{ ...running(0), state: "needs_you", pending_approvals: calls }], {
	waiting: calls.map((c, i) => ({
		id: `approval:${c.req}`,
		kind: "approval",
		tool: "Bash",
		crewmate_id: "c1",
		crewmate_name: "Nami",
		task_id: c.req,
		since: now - 300 + i * 60,
		age_s: 300 - i * 60,
		answer: { via: "agent_approve", req: c.req, values: ["allow", "deny"] },
	})),
});
