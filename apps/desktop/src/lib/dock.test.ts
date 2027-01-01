// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
	DEFAULT_DOCK_PREFS,
	MAX_FACES,
	buildSnapshot,
	listed,
	split,
	startedWaiting,
	waitingKeys,
	withPaths,
} from "./dock.ts";

const fixture = (name) => JSON.parse(readFileSync(join(import.meta.dir, "__fixtures__", name), "utf8"));

const base = {
	now: 1234,
	worktree: () => ({ name: "main", project: "shop", path: "/p/shop" }),
	status: () => undefined,
	projects: [],
	engine: "omp",
};
const chat = (id, conversation, extra = {}) => ({
	id,
	worktreeId: "w",
	kind: "chat",
	agent: "omp",
	conversation,
	label: "Fix the cart",
	...extra,
});
const crewmate = (id, extra = {}) => ({
	hostKey: "",
	hostName: "Here",
	crewmate: { id, name: "Nami", agent: "omp", state: "idle", ...extra },
});

describe("the snapshot", () => {
	// The reported defect: only terminal agents were listed, so the dock said "No agent running" with agents at work.
	test("lists a project chat, which has no pty", () => {
		const [a] = buildSnapshot({ ...base, tabs: [chat("t", "c1")] }).agents;
		expect(a).toMatchObject({
			key: "chat:c1",
			kind: "chat",
			name: "Fix the cart",
			conversation: "c1",
			cwd: "/p/shop",
		});
		expect(a.pty).toBeUndefined();
	});

	test("lists a crewmate", () => {
		const [a] = buildSnapshot({ ...base, tabs: [], crew: [crewmate("c9", { state: "working" })] }).agents;
		expect(a).toMatchObject({
			key: "crew:/c9",
			kind: "crewmate",
			name: "Nami",
			state: "working",
			project: "Here",
		});
	});

	test("a plain terminal is not an agent, and one conversation in two tabs is one agent", () => {
		const out = buildSnapshot({
			...base,
			tabs: [{ id: "sh", worktreeId: "w", pty: "p" }, chat("a", "c1"), chat("b", "c1")],
		});
		expect(out.agents.map((a) => a.tabId)).toEqual(["a"]);
	});

	// A chat this window never opened has no status of its own: hostd's overview is what knows it works or asks.
	test("takes a chat's state, question and face from hostd's overview", () => {
		const chats = new Map([
			[
				"c1",
				{
					conversation: "c1",
					state: "blocked",
					needs: "approval",
					profile: { name: "Reviewer" },
					look: { color: "#f00" },
					since_ms: 5_000_000_000_000,
				},
			],
		]);
		const [a] = buildSnapshot({ ...base, tabs: [chat("t", "c1")], chats }).agents;
		expect(a).toMatchObject({
			state: "waiting",
			asks: "approval",
			name: "Reviewer",
			look: { color: "#f00" },
			updatedAt: 5_000_000_000_000,
		});
	});

	test("an idle overview row does not hide what the window knows", () => {
		const chats = new Map([["c1", { conversation: "c1", state: "idle" }]]);
		const status = () => ({ state: "done", last_message: "Done.", updated_at: 0, state_started_at: 7 });
		const [a] = buildSnapshot({ ...base, tabs: [chat("t", "c1")], chats, status, unseen: () => true }).agents;
		expect(a).toMatchObject({ state: "done", unseen: true, lastMessage: "Done.", updatedAt: 7000 });
	});

	test("a crewmate that needs the person says what for", () => {
		const out = buildSnapshot({
			...base,
			tabs: [],
			crew: [
				crewmate("a", { state: "needs_you", pending_approval: {} }),
				crewmate("b", { state: "needs_you" }),
			],
		});
		expect(out.agents.map((a) => [a.state, a.asks])).toEqual([
			["waiting", "approval"],
			["waiting", "question"],
		]);
	});
});

describe("contract with Rust: dock-snapshot.json", () => {
	test("is exactly what buildSnapshot produces (Rust reads this very file in dock.rs)", () => {
		const worktrees = {
			"wt-api": { name: "main", project: "api", path: "/p/api" },
			"wt-web": { name: "feat-login", project: "web", path: "/p/web" },
		};
		const status = {
			"tab-api": { state: "working", last_message: "Reading src/routes/login.ts…", updated_at: 1000 },
			"tab-web": { state: "waiting", last_message: "Run `rm -rf node_modules`?", updated_at: 900 },
		};
		const built = buildSnapshot({
			now: 1234,
			tabs: [
				{ id: "tab-api", worktreeId: "wt-api", agent: "omp", pty: "pty-1" },
				{ id: "tab-web", worktreeId: "wt-web", agent: "claude", pty: "pty-2" },
				{
					id: "tab-chat",
					worktreeId: "wt-api",
					kind: "chat",
					agent: "omp",
					conversation: "c1",
					label: "Fix the cart",
				},
			],
			worktree: (id) => worktrees[id],
			status: (id) => status[id],
			crew: [crewmate("c9", { state: "working", last: { text: "On it.", ts: 5 } })],
			projects: [{ id: "wt-api", name: "api", path: "/p/api" }],
			engine: "omp",
		});
		expect(built).toEqual(fixture("dock-snapshot.json"));
	});
});

const agent = (key, state, updatedAt, kind = "chat") => ({ key, state, updatedAt, kind });

describe("what the bar lists", () => {
	test("pinned first, then who waits for you, who works, and the most recent", () => {
		const agents = [
			agent("old", "idle", 1),
			agent("new", "done", 9),
			agent("busy", "working", 2),
			agent("asks", "waiting", 3),
			agent("mine", "idle", 0),
		];
		const out = listed(agents, { ...DEFAULT_DOCK_PREFS, pinned: ["mine"] });
		expect(out.map((a) => a.key)).toEqual(["mine", "asks", "busy", "new", "old"]);
	});

	test("chats and terminals, and crewmates, can each be left out", () => {
		const agents = [
			agent("c", "idle", 1),
			agent("t", "idle", 1, "terminal"),
			agent("m", "idle", 1, "crewmate"),
		];
		const keys = (p) => listed(agents, { ...DEFAULT_DOCK_PREFS, ...p }).map((a) => a.key);
		expect(keys({ listChats: false })).toEqual(["m"]);
		expect(keys({ listCrewmates: false })).toEqual(["c", "t"]);
	});

	test("more than eight go behind the +N, in order", () => {
		const agents = Array.from({ length: MAX_FACES + 3 }, (_, i) => agent(`a${i}`, "idle", 100 - i));
		const { faces, rest } = split(agents);
		expect(faces).toHaveLength(8);
		expect(rest.map((a) => a.key)).toEqual(["a8", "a9", "a10"]);
	});
});

describe("who started to wait", () => {
	test("only the new ones, and never a muted one", () => {
		const agents = [
			agent("a", "waiting", 1),
			agent("b", "waiting", 1),
			agent("c", "waiting", 1),
			agent("d", "working", 1),
		];
		const before = waitingKeys([agents[0]]);
		expect(startedWaiting(before, agents, ["c"]).map((a) => a.key)).toEqual(["b"]);
		expect(startedWaiting(waitingKeys(agents), agents, [])).toEqual([]);
	});
});

describe("withPaths: a capture sent to a terminal agent", () => {
	test("the paths follow what was typed, quoted when they hold spaces", () => {
		const shot = { path: "/tmp/Screen Shot.png", kind: "screenshot" };
		const clip = { path: "/tmp/clip.mp4", kind: "recording" };
		expect(withPaths(" look ", [shot, clip])).toBe('look\n@"/tmp/Screen Shot.png"\n@/tmp/clip.mp4');
		expect(withPaths("", [clip])).toBe("@/tmp/clip.mp4");
	});
});
