// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";
import rows from "../__fixtures__/project-config-services.json";
import { inLocale } from "../../../test/locale.ts";

// The real Panel and everything on its first screen; only the canvas charts are a probe.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { default: ChartsProbe } = await import("../../../test/ChartsProbe.svelte");
await mockModule(resolve(import.meta.dir, "./Charts.svelte"), () => ({ default: ChartsProbe }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "ButtonGroup", "Spinner", "EmptyState", "Tooltip", "Kbd");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { metrics } = await import("./metrics.svelte.ts");
const { default: Panel } = await import("./Panel.svelte");
const { detailsChoice } = await import("./detailsChoice.svelte.ts");

let done: (() => void)[] = [];
afterEach(() => {
	done.forEach((f) => f());
	done = [];
	detailsChoice.value = null;
	localStorage.removeItem("atlas.panel.details");
});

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

/** Gives the panel's scroll box a height, which this DOM does not lay out. */
function tall(px: number) {
	const own = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
	Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => px });
	done.push(() =>
		own
			? Object.defineProperty(HTMLElement.prototype, "clientHeight", own)
			: delete HTMLElement.prototype.clientHeight,
	);
}
const expanded = (t) => t.querySelector(".disclose").getAttribute("aria-expanded");

test("details start open with room and nothing failed, closed after a failure, and the person's choice wins", () => {
	tall(900);
	metrics.sample(Date.now());
	const ok = open("roomy", [row("api"), row("web")]);
	metrics.sample(Date.now() + 3000);
	flushSync();
	expect(expanded(ok)).toBe("true");
	const bad = open("roomy-failed", [row("api"), row("web", "failed")]);
	expect(expanded(bad)).toBe("false");
	ok.querySelector(".disclose").click();
	flushSync();
	expect(localStorage.getItem("atlas.panel.details")).toBe("closed");
	const next = open("roomy-next", [row("api")]);
	metrics.sample(Date.now() + 6000);
	flushSync();
	expect(expanded(next)).toBe("false");
});

test("a running row says its port and measures on its second line", () => {
	const t = open("facts", [{ ...row("api"), port: 24310, cpu: 1, mem_mb: 42 }]);
	expect(t.querySelector('[data-service="api"] .meta').textContent.trim()).toBe(":24310 · 1% · 42 MB");
});

// The runner's row carries `note` in English plus its code: the person reads their own language; an unknown code stays.
test("a coded reason is told in the display language, an unknown one as the runner wrote it", async () => {
	const coded = (code, note) => ({ ...row("pay", "failed"), note, note_code: code, note_args: {} });
	await inLocale("pt-BR", () => {
		const known = open("pt-known", [coded("sched.exited_error", "exited with error")]);
		expect(known.querySelector(".status li .what span").textContent).toBe("encerrou com erro");
		const unknown = open("pt-unknown", [coded("sched.from_the_future", "words of a newer runner")]);
		expect(unknown.querySelector(".status li .what span").textContent).toBe("words of a newer runner");
	});
});

// Seen at 700 px: the charts stack there, so the height that fits them side by side would open "Details" into a scroll.
test("details stay closed where the stacked charts would not fit", () => {
	tall(400);
	metrics.sample(Date.now());
	const t = open("short", [row("api")]);
	metrics.sample(Date.now() + 3000);
	flushSync();
	expect(expanded(t)).toBe("false");
});

// What `project_config` really sends (written by atlas-desktop's `project_config_service_rows_fixture_is_the_real_output`):
// a port alone does not say a service is HTTP, and neither does it say it is not.
function configured(id: string, defs) {
	const t = open(
		id,
		defs.map((d) => row(d.name)),
	);
	store.configs[id] = { services: defs, setup: {} };
	flushSync();
	return {
		top: [...t.querySelectorAll(".status .quick button")].map((b) => b.textContent.trim()),
		rows: defs
			.filter((d) => t.querySelector(`[data-service="${d.name}"] [aria-label^="Open http"]`))
			.map((d) => d.name),
	};
}

test("a project the detector recognised keeps its way into the app", () => {
	expect(configured("detected", rows.detected)).toEqual({ top: ["Open dev"], rows: ["dev"] });
});

// "Open banco" offered a database port to the browser.
test("what answers HTTP is offered first, a plain port after it, a database or cache not at all", () => {
	expect(configured("written", rows.written)).toEqual({
		top: ["Open zed", "Open site"],
		rows: ["site", "zed"],
	});
});
