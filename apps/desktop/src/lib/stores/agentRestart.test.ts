// @ts-nocheck bun test runtime types are not part of the app tsconfig
// #1439: Restart on an agent tab replayed the launch argv: a new, empty session and the first prompt sent (and paid)
// again. It must continue the tab's own session.
import "../../../test/setup.ts";
import { afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

const asked = [];
let notMoved = null;
const bound = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "agent_bind") bound.push(args);
		if (cmd !== "agent_command") return null;
		asked.push(args);
		const tail = args.resume ? ["--resume", args.resume] : [];
		return {
			argv: [args.agent, ...tail],
			env: { ATLAS_WORKTREE_ID: args.worktreeId },
			label: args.agent,
			notMoved,
		};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { restartTab } = await import("#lib/stores/agentRestart.ts");

const saved = [ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.restart];
const restarted = [];
ws.restart = async (id) => void restarted.push(id);
afterAll(() => {
	[ws.doc.tabs, ws.doc.worktrees, ws.doc.feed, ws.restart] = saved;
	delete agents.status.r1;
});
beforeEach(() => {
	notMoved = null;
	asked.length = bound.length = restarted.length = 0;
	delete agents.status.r1;
	ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/w", name: "w", isMain: true }];
});
const tabWith = (agent, extra = {}) => {
	ws.doc.tabs = [
		{ id: "r1", worktreeId: "w", kind: "terminal", agent, argv: [agent, "fix the bug"], ...extra },
	];
	return ws.doc.tabs[0];
};
const heard = (agent, extra) =>
	agents.apply("r1", {
		state: "done",
		agent,
		session_id: "S1",
		session_file: "/s/a.jsonl",
		prompt: "fix the bug",
		...extra,
	});

test("omp resumes the session file of this tab and the first prompt is not sent again", async () => {
	const tab = tabWith("omp");
	heard("omp");
	await restartTab("r1");
	expect(asked).toEqual([
		{ agent: "omp", tabId: "r1", worktreeId: "w", prompt: null, resume: "/s/a.jsonl", cwd: null },
	]);
	expect(ws.tab("r1").argv).toEqual(["omp", "--resume", "/s/a.jsonl"]);
	expect(tab.argv).not.toContain("fix the bug");
	expect(restarted).toEqual(["r1"]);
});

test("claude and codex resume by session id, also after hostd forgot the pane", async () => {
	tabWith("claude");
	heard("claude");
	delete agents.status.r1;
	await restartTab("r1");
	expect(asked[0].resume).toBe("S1");
});

test("a chat tab keeps speaking the chat protocol", async () => {
	tabWith("omp", { chat: true });
	heard("omp");
	await restartTab("r1");
	expect(ws.tab("r1").argv).toEqual(["omp", "--resume", "/s/a.jsonl", "--mode", "rpc-ui"]);
});

test("a session with no conversation yet is not resumed", async () => {
	tabWith("omp");
	heard("omp", { prompt: null, last_message: null });
	await restartTab("r1");
	expect(asked[0].resume).toBeNull();
});

test("a plain terminal restarts as it was", async () => {
	ws.doc.tabs = [{ id: "r1", worktreeId: "w", kind: "terminal", argv: ["htop"] }];
	await restartTab("r1");
	expect(asked).toEqual([]);
	expect(restarted).toEqual(["r1"]);
});

// Codex's hooks carry no pane key: they are matched by folder, which changes when the tab followed the agent.
test("the restarted agent is bound to the folder it starts in", async () => {
	tabWith("codex", { cwd: "/w-moved" });
	await restartTab("r1");
	expect(bound).toEqual([{ pane: "r1", agent: "codex", cwd: "/w-moved" }]);
});

// An omp that cannot move its session still restarts the tab, and says where it went on.
test("a session omp could not move is resumed all the same", async () => {
	tabWith("omp");
	heard("omp");
	notMoved = "unknown command: session";
	expect(await restartTab("r1")).toBe("unknown command: session");
	expect(restarted).toEqual(["r1"]);
});

// `omp --resume` goes back to the folder saved in the session. Only a tab the user took along (Move tab there) asks for
// the session to be moved; dragging it to the tab's folder otherwise undid the agent's own `/move`.
test("Restart continues where the agent went when the user did not move the tab", async () => {
	tabWith("omp", { cwd: "/w" });
	heard("omp", { work_dir: "/w-b" });
	await restartTab("r1");
	expect(asked[0].cwd).toBeNull();
});

test("Restart takes the session to the worktree the user moved the tab to, once", async () => {
	tabWith("omp", { cwd: "/w-b", moveSession: true });
	heard("omp");
	await restartTab("r1");
	await restartTab("r1");
	expect(asked.map((a) => a.cwd)).toEqual(["/w-b", null]);
});

test("an agent that left the folder the tab was moved to is not dragged back", async () => {
	tabWith("omp", { cwd: "/w-b", moveSession: true });
	heard("omp", { work_dir: "/w-c" });
	await restartTab("r1");
	expect(asked[0].cwd).toBeNull();
});

test("a session omp could not move is moved on the next Restart", async () => {
	tabWith("omp", { cwd: "/w-b", moveSession: true });
	heard("omp");
	notMoved = "unknown command: session";
	await restartTab("r1");
	await restartTab("r1");
	expect(asked.map((a) => a.cwd)).toEqual(["/w-b", "/w-b"]);
});

test("Codex keeps being told the folder of a moved tab: it records it only with its next turn", async () => {
	tabWith("codex", { cwd: "/w-b", moveSession: true });
	heard("codex");
	await restartTab("r1");
	await restartTab("r1");
	expect(asked.map((a) => a.cwd)).toEqual(["/w-b", "/w-b"]);
});
