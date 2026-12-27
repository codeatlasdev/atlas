// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";

// The real Panel and everything on its first screen; only the canvas charts are a probe.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { default: ChartsProbe } = await import("../../../test/ChartsProbe.svelte");
await mockModule(resolve(import.meta.dir, "./Charts.svelte"), () => ({ default: ChartsProbe }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Spinner", "EmptyState", "Tooltip", "Kbd");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { metrics } = await import("./metrics.svelte.ts");
const { default: Panel } = await import("./Panel.svelte");

let done: (() => void)[] = [];
afterEach(() => (done.forEach((f) => f()), (done = [])));

const row = (name: string, state = "running") => ({
	name,
	state,
	exit_code: state === "failed" ? 1 : null,
	restarts: 0,
	note: state === "failed" ? "ended with an error" : null,
});

function open(id: string, rows) {
	const project = { ...views.detected, id, name: id, root: `/projects/${id}`, running: true };
	store.projects = [project];
	store.configs[id] = {
		services: rows.map((r) => ({ name: r.name, enabled: true, depends_on: [] })),
		setup: {},
	};
	store.live[id] = { services: rows, mode: "runner", tunnel: null, events: [], operation: null };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Panel, { target, props: { project } }));
	done.push(() => (unmount(app), target.remove()));
	return target;
}

// Regression #1534: the panel opened before the first metrics sample, and said "Starting…" forever, beside a failed
// service and four running ones: the uptime never read anything that changes.
test("a stack that is up stops saying it is starting once a sample has seen it", () => {
	const t = open("late", [row("api"), row("web"), row("pay", "failed")]);
	metrics.sample(Date.now());
	flushSync();
	expect(t.textContent).not.toContain("Starting");
	expect(t.textContent).toContain("Up ");
});

test("a stack whose every service failed never says it is starting", () => {
	const t = open("dead", [row("api", "failed"), row("web", "failed")]);
	metrics.sample(Date.now());
	flushSync();
	expect(t.textContent).not.toContain("Starting");
});

// The top block answers "what needs me": the service's own last error line, not the runner's "ended with an error",
// and not whatever it printed after it.
test("a failed service is told at the top with its last error line, Logs and Restart", () => {
	const id = "why";
	const calls = [];
	const t = open(id, [row("api"), row("pay", "failed")]);
	const line = (text, level) => ({ name: "pay", line: text, level, seq: 0, ts: Date.now() });
	store.logs(id).push([line("connection refused at 127.0.0.1:5432", "error"), line("bye", "info")]);
	store.live[id].logRev = 1;
	flushSync();
	const top = t.querySelector(".status");
	expect(top.querySelector("h2").textContent).toBe("pay stopped with an error");
	expect(top.querySelector(".line").textContent).toBe("connection refused at 127.0.0.1:5432");
	expect([...top.querySelectorAll("li button")].map((b) => b.textContent.trim())).toEqual([
		"Logs",
		"Restart",
	]);
});

test("a stopped project has exactly one Start", () => {
	const t = open("idle", [row("api"), row("web")]);
	const project = { ...store.projects[0], running: false };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Panel, { target, props: { project } }));
	done.push(() => (unmount(app), target.remove()));
	const starts = [...target.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Start");
	expect(starts).toHaveLength(1);
	expect(target.querySelector("h2").textContent).toBe("Everything is stopped");
});
