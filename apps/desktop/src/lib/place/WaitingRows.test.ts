// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// What waits, on the real stores: the question itself, the project, oldest first whoever asks.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: WaitingRows } = await import("./WaitingRows.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");

test("a crewmate's row reads its question and its project, and the oldest comes first", () => {
	const nami = {
		id: "c1",
		name: "Nami",
		role: "",
		agent: "omp",
		approval: "ask",
		state: "needs_you",
		status: "active",
		queued: 0,
		project: { kind: "git", url: "git@github.com:acme/shop.git" },
	};
	const before = [store.projects, crew.servers, crew.attention, crew.boardTasks];
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null }];
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [nami] }];
	const ask = { id: "q1", question: "Keep 200 rows or 150?", options: [] };
	crew.boardTasks = new Map([["ssh:box\0c1", [{ id: "t-ask", prompt: "Page size", state: "running", ask }]]]);
	const entry = {
		id: "question:q1",
		kind: "question",
		crewmateId: "c1",
		crewmateName: "Nami",
		taskId: "t-ask",
		since: Date.now() - 420_000,
		ageS: 420,
		answer: { via: "crewmate_answer", ask_id: "q1", values: ["200", "150"] },
	};
	const agent = (id, name, ago) => ({
		tab: { id, worktreeId: "shop" },
		repoId: "shop",
		agent: "omp",
		at: "shop",
		name,
		said: "Allow: git push",
		state: "blocked",
		since: Date.now() - ago,
	});
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(WaitingRows, {
			target,
			props: {
				agents: [agent("a", "Release notes", 300_000), agent("b", "Old one", 900_000)],
				entries: [{ hostKey: "ssh:box", entry, readAt: Date.now() }],
			},
		}),
	);
	const titles = [...target.querySelectorAll(".what")].map((e) => e.textContent);
	expect(titles).toEqual(["Old one", "Keep 200 rows or 150?", "Release notes"]);
	const who = target.querySelectorAll(".means")[1].textContent;
	expect(who).toContain("Nami · shop");
	expect(who).not.toContain("Pick one");
	unmount(app);
	target.remove();
	[store.projects, crew.servers, crew.attention, crew.boardTasks] = before;
});

test("a held call says its command, and Allow is there only when all of it is", () => {
	const call = (req, command) => ({
		req,
		tool_name: "Bash",
		tool_input: { command },
		pane_key: `crew:c1:${req}`,
	});
	const nami = {
		id: "c1",
		name: "Nami",
		role: "",
		agent: "omp",
		approval: "ask",
		state: "needs_you",
		status: "active",
		queued: 0,
		pending_approvals: [call("r1", "git push origin main"), call("r2", "bun test\nrm -rf dist")],
	};
	const before = [crew.servers, crew.boardTasks];
	crew.servers = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [nami] }];
	const entry = (req, ago) => ({
		id: `approval:${req}`,
		kind: "approval",
		tool: "Bash",
		crewmateId: "c1",
		crewmateName: "Nami",
		taskId: req,
		since: Date.now() - ago,
		ageS: ago / 1000,
		answer: { via: "agent_approve", req, values: ["allow", "deny"] },
	});
	const target = document.createElement("div");
	document.body.append(target);
	const entries = [entry("r1", 9000), entry("r2", 5000)].map((e) => ({
		hostKey: "ssh:box",
		entry: e,
		readAt: Date.now(),
	}));
	const app = flushSync(() => mount(WaitingRows, { target, props: { agents: [], entries } }));
	const rows = [...target.querySelectorAll("li")].map((li) => ({
		what: li.querySelector(".what").textContent,
		buttons: [...li.querySelectorAll(".act button")].map((b) => b.textContent.trim()),
	}));
	expect(rows).toEqual([
		{ what: "Wants to run git push origin main", buttons: ["Allow", "Deny"] },
		{ what: "Wants to run bun test…", buttons: ["Deny", "Review"] },
	]);
	unmount(app);
	target.remove();
	[crew.servers, crew.boardTasks] = before;
});
