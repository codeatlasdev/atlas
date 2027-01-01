// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The servers of a worktree are on the empty page of a browser tab. Two bugs of the panel they came from: the pids were
// read before `syncPtys` refreshed them (a terminal opened since the last sync never showed its server), and a port had
// no service name.
let answer;
const calls = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "listening_ports") return answer();
		if (cmd === "ssh_forward") return 40001;
		if (cmd === "host_exec" || cmd === "host_call") return answer();
	},
}));
const { flushSync, mount, unmount } = await import("svelte");
const { default: PortsHere } = await import("./PortsHere.svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");

const svc = (name, port, url = null) => ({
	name,
	port,
	url,
	enabled: true,
	kind: "web",
	open_key: null,
	target: null,
	command: null,
	dir: null,
	depends_on: [],
});
let app, syncPtys;
const opened = [];
const rows = () => [...document.querySelectorAll("li")].map((r) => r.textContent.replace(/\s+/g, " ").trim());
const show = () => {
	app = mount(PortsHere, {
		target: document.body,
		props: { worktreeId: "w1", onopen: (u) => opened.push(u) },
	});
	flushSync();
};

beforeEach(() => {
	calls.length = opened.length = 0;
	syncPtys = ws.syncPtys;
	ws.doc.worktrees = [{ id: "w1", repoId: "w1", path: "/repo", name: "app" }];
	ws.ptys = {};
	ws.syncPtys = async () => {
		ws.ptys = {
			p1: { pty: "p1", cwd: "/repo", argv: [], scope: { worktree_id: "w1" }, pid: 4242, exited: null },
		};
	};
	store.configs = {
		w1: { name: "app", services: [svc("api", 3000, "http://api.app.localhost:7980"), svc("web", 8080)] },
	};
	store.live = { w1: { services: [{ name: "web", state: "running" }] } };
});
afterEach(() => {
	if (app) unmount(app);
	app = undefined;
	ws.syncPtys = syncPtys;
	ws.doc.worktrees = [];
	store.configs = {};
	store.live = {};
	document.body.innerHTML = "";
});

test("a terminal opened since the last sync, a declared service and a running one are each a row; a press opens it", async () => {
	answer = () => [
		{ port: 5173, pid: 4242, command: "node" },
		{ port: 3000, pid: 4242, command: "bun" },
	];
	show();
	await until(() => rows().length === 3, "three servers");
	expect(calls.find(([c]) => c === "listening_ports")[1]).toEqual({ pids: [4242] });
	expect(rows()).toEqual(["api :3000", "localhost:5173 node (4242)", "web :8080"]);
	for (const b of document.querySelectorAll("li button")) b.click();
	await until(() => opened.length === 3, "three addresses");
	// A service with a name of its own opens there; the rest at their port.
	expect(opened.sort()).toEqual([
		"http://api.app.localhost:7980",
		"http://localhost:5173",
		"http://localhost:8080",
	]);
});

test("ports that cannot be read say why, and a declared service that runs is still there", async () => {
	answer = () => Promise.reject("lsof is not available");
	show();
	await until(() => document.querySelector("[role=alert]"), "the reason");
	expect(document.querySelector("[role=alert]").textContent).toContain("lsof is not available");
	expect(rows()).toEqual(["web :8080"]);
});

test("nothing running draws nothing: the page keeps its one line", async () => {
	answer = () => [];
	store.live = {};
	show();
	await until(() => calls.some(([c]) => c === "listening_ports"), "the read");
	await new Promise((r) => setTimeout(r));
	expect(document.querySelector("section")).toBeNull();
});
