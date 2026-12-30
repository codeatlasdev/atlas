// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The panel with no crewmate open shows the crew itself (audit 1.5.0-alpha.32, L5-035): it was a line drawing, one
// sentence and a button.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { default: WorkspaceEmpty } = await import("./WorkspaceEmpty.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");

const HOST = "ssh:atlas-crew@box";
const mate = (id: string, name: string, state: string, over = {}) => ({
	id,
	name,
	state,
	agent: "omp",
	...over,
});
let done: (() => void) | undefined;
let opened: unknown[];
let spy;

beforeEach(() => {
	opened = [];
	spy = spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
});
afterEach(() => {
	done?.();
	done = undefined;
	spy.mockRestore();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	document.body.innerHTML = "";
});

function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(WorkspaceEmpty, { target }));
	done = () => (unmount(app), target.remove());
	return target;
}
const cards = (t: ParentNode) => [...t.querySelectorAll('[data-testid="crew-card"]')] as HTMLButtonElement[];
const words = (el: Element) => el.textContent.replace(/\s+/g, " ").trim();

test("each crewmate is on the panel with what it is doing, who needs you first, and a click opens its chat", () => {
	crew.servers = [
		{
			key: HOST,
			name: "box",
			ok: true,
			conn: "ok",
			crewmates: [mate("a", "Nami", "working"), mate("b", "Zoro", "idle"), mate("c", "Robin", "needs_you")],
		},
	];
	const t = render();
	const [first, ...rest] = cards(t).map(words);
	expect(first).toContain("Robin");
	expect(first).toContain("Waiting for you");
	expect(rest.join(" | ")).toMatch(/Nami.*Working.*Zoro.*Idle/);
	cards(t)[0].click();
	expect(opened).toEqual([[HOST, "c"]]);
});

test("a server that cannot be reached says so on its crewmates", () => {
	crew.servers = [
		{ key: HOST, name: "box", ok: false, conn: "unreachable", crewmates: [mate("a", "Nami", "idle")] },
	];
	const t = render();
	expect(words(cards(t)[0])).toContain("Offline");
});

test("while the servers are being read it says it is connecting, and with no crewmate it says so", () => {
	crew.servers = [{ key: HOST, name: "box", ok: true, conn: "loading", crewmates: [] }];
	let t = render();
	expect(t.textContent).toContain("Connecting");
	expect(cards(t)).toHaveLength(0);
	done();
	crew.servers = [{ key: HOST, name: "box", ok: true, conn: "ok", crewmates: [] }];
	t = render();
	expect(t.textContent).toContain("Nobody is on your crew yet");
	expect(cards(t)).toHaveLength(0);
});
