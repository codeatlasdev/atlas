/** The sessions the scenes of the chat share, as hostd's `chat_sessions` lists them: of every engine, in every state. */
const HOUR = 3_600_000;
const session = (
	id: string,
	agent: string,
	title: string,
	hours: number,
	more: Record<string, unknown> = {},
) => ({
	agent,
	session_id: id,
	title,
	cwd: "/projects/shop",
	updated_ms: Date.now() - hours * HOUR,
	...more,
});

export const chatSessions = {
	more: true,
	unreadable: [],
	sessions: [
		session("a", "omp", "Fix the cart total", 0, {
			open: { in: "terminal", state: "working", pane: "p" },
		}),
		session("b", "claude", "Which currency for the invoice?", 0, {
			open: { in: "chat", state: "waiting" },
			conversation: "c7",
		}),
		session("c", "codex", "Count the orders of today", 1),
		session("d", "claude", "Migrate the invoices table to the new schema without losing a row", 26),
		session("e", "omp", "Coupon at checkout", 50, {
			cwd: "/home/ana/.atlas/worktrees/shop/coupon",
			folder_gone: true,
		}),
		session("f", "claude", "Write the release notes", 0, { outside: true }),
	],
};
