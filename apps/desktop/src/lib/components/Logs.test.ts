// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";

// Audit 2026-12-23, row 9: "Logs" on a service card with the Logs tab already open showed the previous filter, and a
// newly opened tab was filtered by whichever card happened to have focus. Real Panel and Logs; the cards are a probe.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { default: NamedStub } = await import("../../../test/NamedStub.svelte");
const stub = (name: string) => ({ default: (anchor, props) => NamedStub(anchor, { ...props, name }) });
let showLogs: (name: string) => void;
await mockModule(resolve(import.meta.dir, "../panel/ServiceGrid.svelte"), () => ({
	default: (_anchor, props) => void (showLogs = props.onlogs),
}));
for (const f of ["Charts", "PanelHeader", "PanelKpis", "QuickLinks", "StartInvite"])
	await mockModule(resolve(import.meta.dir, `../panel/${f}.svelte`), () => stub(f));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Chip", "Spinner", "EmptyState");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: Panel } = await import("../panel/Panel.svelte");
const { default: Logs } = await import("./Logs.svelte");

let done: (() => void)[] = [];
afterEach(() => (done.forEach((f) => f()), (done = [])));

const project = {
	...views.detected,
	id: "logsreq",
	name: "logsreq",
	root: "/projects/logsreq",
	running: true,
};
store.projects = [project];
store.configs[project.id] = { services: ["api", "web"].map((name) => ({ name, enabled: true, port: null })) };

async function open(Component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	done.push(() => (unmount(app), target.remove()));
	await tick();
	flushSync();
	return target;
}
const selected = (t) =>
	[...t.querySelectorAll('.chips [aria-pressed="true"]')].map((c) => c.textContent.trim());
const settle = async () => {
	for (let i = 0; i < 5; i++) (flushSync(), await tick());
};

test("a new Logs tab is not filtered by whichever card has focus", async () => {
	store.focusedService = "web";
	const logs = await open(Logs, { project });
	expect(selected(logs)).toEqual(["All"]);
});

test("'Logs' on a card narrows a Logs tab that is already open, and one opened afterwards", async () => {
	const logs = await open(Logs, { project });
	await open(Panel, { project });
	showLogs("api");
	await settle();
	expect(selected(logs)).toEqual(["api"]);
	showLogs("web");
	await settle();
	expect(selected(logs)).toEqual(["web"]);
	done.shift()();
	showLogs("api");
	const later = await open(Logs, { project });
	await settle();
	expect(selected(later)).toEqual(["api"]);
});

/** Svelte's writes, the store's frame and the view's. */
async function frames() {
	for (let i = 0; i < 6; i++) {
		flushSync();
		await tick();
		const { promise, resolve } = Promise.withResolvers();
		requestAnimationFrame(resolve);
		await promise;
	}
}

// The buffer drops its oldest lines past 50,000 lines or 64 MB, and the view started mid-history without a word.
test("the view says older lines were dropped, and which file has them, only once some were", async () => {
	store.live[project.id] = { services: [], events: [], logRev: 0, logsLoaded: true };
	store.apply(project.id, { t: "logs", lines: [{ name: "api", line: "ready", stream: "stdout", ts: 1 }] });
	const logs = await open(Logs, { project });
	await frames();
	expect(logs.textContent).not.toContain(".logs/");
	const body = "x".repeat(16 * 1024);
	for (let i = 0; i < 30; i++)
		store.apply(project.id, {
			t: "logs",
			lines: Array.from({ length: 100 }, (_, k) => ({ name: "api", line: body, stream: "stdout", ts: k })),
		});
	await frames();
	expect(logs.textContent).toContain("Older lines were dropped");
	expect(logs.textContent).toContain(".logs/<service>.log");
	showLogs ??= () => {};
	await open(Panel, { project });
	showLogs("api");
	await frames();
	expect(logs.textContent).toContain(".logs/api.log");
});
