// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { mockModule } from "../../test/mockModule.ts";
import { tauriMock } from "../../test/tauri.ts";
import views from "./__fixtures__/project-views.json";
import { infiniteAnimations, loadStyles, loops } from "../../test/motion.ts";

// Incident (#289, docs/perf/linux-webkit-study.md): a project whose services are all up kept the header's halo, the
// sidebar dot's ring and the space strip's breathing running for as long as the app was open, which holds WebKitGTK's
// compositing pipeline at 60 fps (27.8 % of a core on a GPU, 58 % on llvmpipe). Healthy is a settled state: still.
// Real components, real compiled CSS.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
// The theme store globs bundled themes with Vite, which bun cannot do (Terminal.test.ts mocks it the same way).
await mockModule("#lib/stores/theme.svelte.ts", () => ({ themes: { xterm: {} } }), { real: false });
const { projectsMock } = await import("../../test/projectsMock.ts");
await mockModule("#lib/components/sidebar/projects.ts", () => projectsMock(), { real: false });
const { default: NamedStub } = await import("../../test/NamedStub.svelte");
const stub = (name: string) => ({ default: (anchor, props) => NamedStub(anchor, { ...props, name }) });
await mockModule("#lib/shell/Crumbs.svelte", () => stub("crumbs"), { real: false });
await mockModule("#lib/shell/RightToggle.svelte", () => stub("right-toggle"), { real: false });
await mockModule("#lib/panel/PanelOps.svelte", () => stub("panel-ops"), { real: false });
await (
	await import("../../test/uiKit.ts")
).useRealKit(
	"Button",
	"ButtonGroup",
	"Spinner",
	"Kbd",
	"Tooltip",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuLabel",
	"DropdownMenu/DropdownMenuSeparator",
	"NotificationBell",
);
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { default: ProjectHeader } = await import("../routes/(app)/ProjectHeader.svelte");
const { default: ProjectHead } = await import("./components/sidebar/ProjectHead.svelte");
const { default: SpaceDots } = await import("./shell/SpaceDots.svelte");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { until } = await import("../../test/until.ts");

const src = (p: string) => new URL(p, import.meta.url).pathname;
let done: (() => void)[] = [];
afterEach(() => (done.forEach((f) => f()), (done = [])));

function up(states: string[], id = "shop") {
	const p = {
		...views.detected,
		id,
		name: id,
		root: `/projects/${id}`,
		running: true,
		services_total: states.length,
	};
	store.live[id] = {
		services: states.map((state, i) => ({ name: `s${i}`, state })),
		mode: "up",
		tunnel: null,
		events: [],
		operation: null,
	};
	return p;
}

async function render(component, props, css: string[]) {
	done.push(await loadStyles(css.map(src), [src("../app.css")]));
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done.push(() => (unmount(app), target.remove()));
	return target;
}

test("a project header whose services are all up is still", async () => {
	const p = up(["running", "running"]);
	store.projects = [p];
	const t = await render(ProjectHeader, { p }, ["../routes/(app)/ProjectHeader.svelte"]);
	expect(t.querySelector(".dot.pulse")).not.toBeNull();
	expect(infiniteAnimations(t)).toEqual([]);
});

// A starting one pulses to say so, for a few seconds (loadingMotion.test.ts, #815): `infinite` would keep the compositor at 60 fps.
test("a healthy project's row in the sidebar is still, a starting one pulses for a few seconds", async () => {
	const ok = up(["running"], "ok");
	const starting = up(["running", "starting"], "go");
	store.projects = [ok, starting];
	const css = ["./components/sidebar/ProjectHead.svelte"];
	const row = (r) => render(ProjectHead, { r, active: false }, css);
	expect(infiniteAnimations(await row(ok))).toEqual([]);
	const t = await row(starting);
	expect(infiniteAnimations(t)).toEqual([]);
	const pulse = loops(t).filter((l) => l.name === "pulse");
	expect(pulse.length).toBeGreaterThan(0);
	expect(pulse.every((l) => l.seconds * l.count >= 2 && l.seconds * l.count <= 15)).toBe(true);
});

const STRIP = ["./shell/SpaceDots.svelte", "./shell/Signs.svelte"];

test("the space strip says that a stack runs, and is still", async () => {
	store.projects = [up(["running"], "a"), up(["running"], "b")];
	const t = await render(SpaceDots, {}, STRIP);
	await until(() => t.querySelectorAll(".stack.ok").length === 2, "both stacks up");
	expect(infiniteAnimations(t)).toEqual([]);
});

test.each(["linux", "other"])(
	"the ring of an agent at work turns, and on Linux rests as an arc (%s)",
	async (os) => {
		const before = ws.doc.worktrees;
		store.projects = [up([], "a")];
		ws.doc.worktrees = [{ id: "a", repoId: "a", name: "a", path: "/projects/a", branch: "main" }];
		ws.doc.tabs = [{ id: "t", worktreeId: "a", kind: "chat", agent: "omp", label: "omp", createdAt: 1 }];
		agents.status.t = { state: "working" };
		const html = document.documentElement;
		html.classList.toggle("linux", os === "linux");
		done.push(() => {
			html.classList.remove("linux");
			ws.doc.worktrees = before;
			ws.doc.tabs = [];
			delete agents.status.t;
		});
		const t = await render(SpaceDots, {}, STRIP);
		await until(() => t.querySelector(".ring.working"), "the ring of work");
		const { seconds, count } = loops(t).find((l) => l.name.endsWith("turn"));
		if (os === "linux") expect(seconds * count >= 2 && seconds * count <= 15).toBe(true);
		else expect(count).toBe(Infinity);
		// In words too, for who does not see the ring.
		expect(t.querySelector("[role=tab]").getAttribute("aria-label")).toBe("a, 1 working, services up");
	},
);
