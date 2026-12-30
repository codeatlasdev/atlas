// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { resolve } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import views from "../__fixtures__/project-views.json";

// Regression (#1572): with Docker off the panel offers one button, and it must ask the runner to restart the
// compose service itself (what waits on it is brought up by the runner).
const calls: [string, unknown][] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: unknown) => void calls.push([cmd, args]),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { default: NamedStub } = await import("../../../test/NamedStub.svelte");
const stub = (name: string) => ({ default: (anchor, props) => NamedStub(anchor, { ...props, name }) });
for (const f of ["PanelHeader", "PanelKpis", "ServiceGrid", "Charts"])
	await mockModule(resolve(import.meta.dir, `./${f}.svelte`), () => stub(f));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "ButtonGroup", "Spinner", "EmptyState");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: Panel } = await import("./Panel.svelte");

const row = (name: string, note_code: string, note_args = {}) => ({
	name,
	state: "failed",
	note: note_code,
	note_code,
	note_args,
	exit_code: null,
	restarts: 0,
});

test("Try again restarts the compose service that lacks Docker, and only it", async () => {
	const project = {
		...views.detected,
		id: "docker",
		name: "docker",
		root: "/projects/docker",
		running: true,
	};
	store.projects = [project];
	store.configs.docker = { services: ["db", "api"].map((name) => ({ name, enabled: true, port: null })) };
	store.live.docker = {
		services: [row("db", "docker.daemon_down"), row("api", "sched.dependency_failed", { dep: "db" })],
		mode: "runner",
		version: "1.5.0",
		tunnel: null,
		events: [],
		operation: null,
		logRev: 0,
	};
	const target = document.body.appendChild(document.createElement("div"));
	const panel = mount(Panel, { target, props: { project } });
	flushSync();
	const button = target.querySelector<HTMLButtonElement>("li[data-docker] button");
	expect(button?.textContent?.trim()).toBe("Try again");
	calls.length = 0;
	button.click();
	await Promise.resolve();
	expect(calls.filter(([cmd]) => cmd === "service_cmd")).toEqual([
		["service_cmd", { id: "docker", cmd: "restart_service", service: "db" }],
	]);
	unmount(panel);
	target.remove();
});
