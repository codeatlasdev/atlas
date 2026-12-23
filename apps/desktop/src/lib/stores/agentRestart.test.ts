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
	await agents.restart("r1");
	// The folder the tab is in goes along: omp's session is moved there before it resumes.
	expect(asked).toEqual([
		{ agent: "omp", tabId: "r1", worktreeId: "w", prompt: null, resume: "/s/a.jsonl", cwd: "/w" },
	]);
	expect(ws.tab("r1").argv).toEqual(["omp", "--resume", "/s/a.jsonl"]);
	expect(tab.argv).not.toContain("fix the bug");
	expect(restarted).toEqual(["r1"]);
});

test("claude and codex resume by session id, also after hostd forgot the pane", async () => {
	tabWith("claude");
	heard("claude");
	delete agents.status.r1;
	await agents.restart("r1");
	expect(asked[0].resume).toBe("S1");
});

test("a chat tab keeps speaking the chat protocol", async () => {
	tabWith("omp", { chat: true });
	heard("omp");
	await agents.restart("r1");
	expect(ws.tab("r1").argv).toEqual(["omp", "--resume", "/s/a.jsonl", "--mode", "rpc-ui"]);
});

test("a session with no conversation yet is not resumed", async () => {
	tabWith("omp");
	heard("omp", { prompt: null, last_message: null });
	await agents.restart("r1");
	expect(asked[0].resume).toBeNull();
});

test("a plain terminal restarts as it was", async () => {
	ws.doc.tabs = [{ id: "r1", worktreeId: "w", kind: "terminal", argv: ["htop"] }];
	await agents.restart("r1");
	expect(asked).toEqual([]);
	expect(restarted).toEqual(["r1"]);
});

// Codex's hooks carry no pane key: they are matched by folder, which changes when the tab followed the agent.
test("the restarted agent is bound to the folder it starts in", async () => {
	tabWith("codex", { cwd: "/w-moved" });
	await agents.restart("r1");
	expect(bound).toEqual([{ pane: "r1", agent: "codex", cwd: "/w-moved" }]);
});

// An omp that cannot move its session still restarts the tab, and says where it went on.
test("a session omp could not move is resumed all the same", async () => {
	tabWith("omp");
	heard("omp");
	notMoved = "unknown command: session";
	expect(await agents.restart("r1")).toBe("unknown command: session");
	expect(restarted).toEqual(["r1"]);
});
