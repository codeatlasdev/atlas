// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// Regression #1525: the memory warning's "Show" set `machine.open`, but the drawer was mounted only in the project view,
// so in the Crew nothing opened. The real app layout, in the Crew.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async () => null,
	Channel: class {},
	convertFileSrc: (p) => p,
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {}, emit: async () => {} }));
tauriMock("@tauri-apps/api/window", () => ({
	// Whatever the shell asks of its window: a listener that unsubscribes to nothing.
	getCurrentWindow: () => new Proxy({}, { get: () => async () => () => {} }),
}));
await mockModule(
	"$app/navigation",
	() => ({ goto: async () => {}, beforeNavigate() {}, afterNavigate() {} }),
	{ real: false },
);
await mockModule(
	"$app/state",
	() => ({ page: { url: new URL("http://localhost/"), params: {}, route: { id: "/" } } }),
	{
		real: false,
	},
);
// Reduced motion: nothing is left animating when the test ends.
const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
const { flushSync, mount, unmount, createRawSnippet } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { machine } = await import("#lib/panel/machine.svelte.ts");

let done;
afterAll(() => {
	done?.();
	window.matchMedia = realMatchMedia;
	machine.open = false;
	ws.appMode = "ide";
	document.body.innerHTML = "";
});

test("the Machine drawer opens from the Crew", async () => {
	ws.appMode = "crew";
	const { default: Layout } = await import("./+layout.svelte");
	const target = document.body.appendChild(document.createElement("div"));
	const app = flushSync(() =>
		mount(Layout, { target, props: { children: createRawSnippet(() => ({ render: () => "<i></i>" })) } }),
	);
	done = () => unmount(app);
	machine.show();
	const open = () => [...document.querySelectorAll("dialog[open]")].map((d) => d.textContent);
	for (let i = 0; i < 100 && !open().length; i++) {
		await new Promise((r) => setTimeout(r, 20));
		flushSync();
	}
	expect(open().join()).toContain("Machine");
});

// The same class: the drawer of "View output" belongs to the project's page, which the Agents and Dashboard views hide.
test.each(["agents", "dashboard", "file"])(
	"View output from the %s view brings the project's page back",
	async (view) => {
		const { actionOutput } = await import("#lib/panel/actionOutput.svelte.ts");
		ws.appMode = "ide";
		ws.view = view;
		actionOutput.show("shop", 1);
		expect(ws.view).toBe("worktree");
		actionOutput.open = false;
	},
);
