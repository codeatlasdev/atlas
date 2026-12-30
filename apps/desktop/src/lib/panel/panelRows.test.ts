// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, setSystemTime, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";
import { inLocale } from "../../../test/locale.ts";
import { m } from "#lib/i18n/m.ts";

// Incident (#289, docs/perf/linux-webkit-study.md): the runner re-sends every service row every few seconds, and the
// dashboard answered each time with a new array of service names, which rebuilt the charts' series (a canvas redraw per
// chart) and the timeline's lanes although nothing had changed: ~6 ms of the web process per event, on a stack that was
// otherwise still. The real `Panel` and `StateTimeline`; the charts (the kit's canvas) are a probe that records `names`.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { default: NamedStub } = await import("../../../test/NamedStub.svelte");
const { default: ChartsProbe } = await import("../../../test/ChartsProbe.svelte");
const stub = (name: string) => ({ default: (anchor, props) => NamedStub(anchor, { ...props, name }) });
await mockModule(resolve(import.meta.dir, "./Charts.svelte"), () => ({ default: ChartsProbe }));
for (const f of ["PanelHeader", "PanelKpis", "PanelStatus", "ServiceGrid"])
	await mockModule(resolve(import.meta.dir, `./${f}.svelte`), () => stub(f));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "ButtonGroup", "Spinner", "EmptyState");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { metrics } = await import("./metrics.svelte.ts");
const { default: Panel } = await import("./Panel.svelte");

let done: (() => void)[] = [];
afterEach(() => (done.forEach((f) => f()), (done = [])));

const row = (name: string, cpu = 1) => ({
	name,
	state: "running",
	exit_code: null,
	restarts: 0,
	note: null,
	cpu,
	mem_mb: 10,
});

/** A running project with the given services, one metrics sample taken (so the timeline has bands). */
// Its own project id: `metrics` keeps a project's history by slot, so samples at the wall clock left on "shop" made
// liveCharts.test.ts (a fixed clock in 2023, same id) draw nothing after it in the same process (#1186).
function running(names: string[], id = "rows") {
	const project = {
		...views.detected,
		id,
		name: id,
		root: `/projects/${id}`,
		running: true,
		services_total: names.length,
	};
	store.projects = [project];
	store.configs[id] = { services: names.map((name) => ({ name, enabled: true, port: null })) };
	store.live[id] = {
		services: names.map((n) => row(n)),
		mode: "up",
		tunnel: null,
		events: [],
		operation: null,
	};
	metrics.sample(Date.now());
	return project;
}

function open(project) {
	globalThis.__chartNames = [];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Panel, { target, props: { project } }));
	done.push(() => (unmount(app), target.remove(), delete globalThis.__chartNames));
	target.querySelector(".disclose[aria-expanded=false]")?.click();
	flushSync();
	return target;
}

/** What the runner's `rows` event does, with the same values. */
const resend = (id: string, names: string[], cpu = 1) => {
	store.apply(id, { t: "rows", services: names.map((n) => row(n, cpu)), tunnel: null });
	flushSync();
};

test("the same rows sent again do not hand the charts a new set of names or move the timeline", async () => {
	const t = open(running(["api", "web"]));
	expect(t.querySelector(".tl")).not.toBeNull();
	expect(globalThis.__chartNames).toEqual([["api", "web"]]);
	const touched: string[] = [];
	const mo = new MutationObserver((rs) =>
		rs.forEach((r) => touched.push(`${r.type}:${r.attributeName ?? ""}`)),
	);
	mo.observe(t.querySelector(".tl"), {
		subtree: true,
		childList: true,
		attributes: true,
		characterData: true,
	});
	for (let i = 0; i < 3; i++) resend("rows", ["api", "web"], 1 + i);
	await Promise.resolve();
	expect(globalThis.__chartNames).toEqual([["api", "web"]]);
	expect(mo.takeRecords().length + touched.length).toBe(0);
	mo.disconnect();
});

test("a service that appears or goes does reach the charts and the timeline lanes", () => {
	const t = open(running(["api", "web"]));
	resend("rows", ["api", "web", "worker"]);
	expect(globalThis.__chartNames.at(-1)).toEqual(["api", "web", "worker"]);
	resend("rows", ["api", "worker"]);
	expect(globalThis.__chartNames.at(-1)).toEqual(["api", "worker"]);
	expect([...t.querySelectorAll(".tl .lane .label")].map((l) => l.textContent)).toEqual(["api", "worker"]);
});

// Regression: the right edge was the wall clock at render time, not the sample's time, so a sample rendered in the same
// millisecond as the panel left the band where it was (this test failed ~1 run in 20). The clock is frozen here so the
// sample's own time is the only thing that can move the edge.
test("a new sample moves the timeline's right edge to the sample's time, whatever the wall clock says", () => {
	setSystemTime(Date.now());
	try {
		// Its own project: `metrics` is one store for the process, and a history other files left on "rows" can already
		// fill the whole window, where no new sample moves anything.
		const t = open(running(["api"], "edge"));
		const band = () => t.querySelector(".tl .band")?.getAttribute("style");
		const before = band();
		metrics.sample(Date.now() + 6000);
		flushSync();
		expect(band()).not.toBe(before);
	} finally {
		setSystemTime();
	}
});

// Seen on screen: in pt-BR the empty Panel was titled "Node project: nada para executar ainda", the stack label being
// atlas-core's English.
test("a detected project with nothing to run has no English stack label in its pt-BR title", async () => {
	const project = { ...views.detected, id: "bare", name: "bare", root: "/projects/bare", running: false };
	store.projects = [project];
	store.configs.bare = { services: [], detected: "Node project (package.json)" };
	await inLocale("pt-BR", () => {
		const t = open(project);
		expect(t.textContent).toContain(m.panel_no_services_yet());
		expect(t.textContent).not.toContain("Node project");
	});
});
