// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { compile } from "svelte/compiler";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The crew views' switcher, on the real workspace: in every view the full switcher is the one in the shared header
// (`ViewHeader`: centred, same place), the view on screen is the only `aria-current="page"` and `.active`, and the
// sidebar's compact copy says the same. The chat is a stand-in; its switcher is the hover bar over it.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await mockModule(
	join(import.meta.dir, "../stores/theme.svelte.ts"),
	() => ({ themes: { current: { appearance: "light" } } }),
	{ real: false },
);
const StandIn = (await import("../../../test/StandIn.svelte")).default;
await mockModule(join(import.meta.dir, "../../routes/(app)/CrewmateView.svelte"), () => ({
	default: (anchor, props) =>
		StandIn(anchor, {
			name: "chat",
			get props() {
				return { ...props };
			},
		}),
}));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
// The compact switcher's segments are the Tooltip's trigger: the real one renders them.
await uiKit.useRealKit("Tooltip");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Workspace } = await import("./CrewWorkspace.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("./workspace/navigate.svelte.ts");
const { crewView } = await import("./crewView.svelte.ts");

const mate = (id, name) => ({ id, name, role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 });
let done;
beforeEach(() => {
	localStorage.setItem("crew:onboarding:seen", "1");
	crew.servers = [{ key: "", name: "This computer", crewmates: [mate("a", "Ana")], ok: true }];
	crew.selected = { hostKey: "", crewmateId: "a", hostName: "This computer" };
	crewNav.closePanel();
});
afterEach(() => {
	done?.();
	done = undefined;
	crewNav.closePanel();
});
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 60)));
async function render(view) {
	crewView.value = view;
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Workspace, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}

const LABELS = { chat: "Chat", board: "Board", attention: "Needs you", organization: "Organization" };
const active = (switcher) => [...switcher.querySelectorAll(".seg.active")];

for (const view of Object.keys(LABELS)) {
	test(`${view}: the full switcher sits in the shared centred header (or the chat's hover bar), the view on screen the only active one`, async () => {
		const target = await render(view);
		// Chat has no header of its own: its switcher is the hover bar, centred on the same pane and line.
		const home = view === "chat" ? ".bar" : ".col-right .view-head";
		// Needs you and Organization are lazy chunks: under a loaded parallel run they land after any fixed delay.
		await until(() => target.querySelector(`${home} .switcher`), `${view}'s switcher`);
		const switchers = target.querySelectorAll(`${home} .switcher`);
		expect(switchers).toHaveLength(1);
		// No view keeps a copy of its own: besides the hover bar (always mounted, inert) the pane holds that one only.
		expect(target.querySelectorAll(".col-right .switcher")).toHaveLength(view === "chat" ? 0 : 1);

		const on = active(switchers[0]);
		expect(on).toHaveLength(1);
		expect(on[0].getAttribute("aria-current")).toBe("page");
		expect(on[0].textContent).toContain(LABELS[view]);
		// Every other segment is not current: the attribute is absent, not "false".
		const current = switchers[0].querySelectorAll("[aria-current]");
		expect(current).toHaveLength(1);
	});
}

test("the sidebar's compact switcher marks the same view, by its icon's name", async () => {
	const target = await render("board");
	// The board hides the list (`hidden`), but it stays mounted: the compact copy still reads the shared state.
	const compact = target.querySelector(".switcher.compact");
	const on = active(compact);
	expect(on).toHaveLength(1);
	expect(on[0].getAttribute("aria-label")).toBe("Board");
	expect(on[0].getAttribute("aria-current")).toBe("page");
});

test("choosing a view moves the active mark with it", async () => {
	const target = await render("chat");
	const bar = target.querySelector(".bar .switcher");
	[...bar.querySelectorAll(".seg")].find((b) => b.textContent.includes("Board")).click();
	await settle();
	const head = target.querySelector(".col-right .view-head .switcher");
	expect(head).not.toBeNull();
	expect(active(head).map((b) => b.textContent.trim())).toEqual(["Board"]);
	expect(active(target.querySelector(".switcher.compact"))).toHaveLength(1);
});

// Layout: happy-dom has no layout engine, so the x of the switcher is derived from the rules the components ship.
// Chat's hover bar sits at `--crew-center` of the window; every header is a pane starting at the list's right edge
// (Board: the whole window, with the list's width padded back into the header's left). All four must land on the same x.
test("the switcher has one centre on all four views, Board included: window width / 2 + half the list's width", async () => {
	const css = (f) =>
		compile(readFileSync(join(import.meta.dir, f), "utf8"), { filename: f, generate: "client" }).css.code;
	const bar = css("CrewViewBar.svelte");
	const head = css("ViewHeader.svelte");
	const side = css("workspace/CrewSidebar.svelte");

	const listW = Number(bar.match(/--crew-sidebar-w:\s*(\d+)px/)[1]);
	expect(bar).toMatch(/--crew-center:\s*calc\(50% \+ var\(--crew-sidebar-w\) \/ 2\)/);
	// The list is as wide as the variable the centre is built from, and nothing re-centres the bar on the window.
	expect(side).toContain("width: var(--crew-sidebar-w, 270px)");
	expect(bar).not.toMatch(/--crew-center:\s*50%/);
	// The Board hides the list: its header pads exactly that width back in on the left.
	expect(head).toMatch(
		/:root:has\(\.col-left\[hidden\]\)[^{]*\{[^}]*padding-left:\s*calc\(var\(--view-head-inset, 24px\) \+ var\(--crew-sidebar-w, 270px\)\)/,
	);

	const W = 1272;
	const inset = 24;
	const chat = W / 2 + listW / 2;
	// Pane views: header spans [list, W], symmetric padding, switcher in the middle column of 1fr auto 1fr.
	const pane = (listW + inset + (W - inset)) / 2;
	// Board: header spans [0, W] with the list's width added to the left padding.
	const board = (listW + inset + (W - inset)) / 2;
	expect([pane, board]).toEqual([chat, chat]);
});
