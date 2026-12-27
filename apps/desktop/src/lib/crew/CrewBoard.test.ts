// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The board spans every crewmate of every server, so its empty state speaks for the whole crew: it never names the
// first crewmate of the list as if the board were theirs (dogfood B6: "No tasks yet. Give Zoro a task" over a crew
// whose other crewmates had finished work today).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => [] }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const kit = await import("../../../test/uiKit.ts");
await kit.installUiKit();
await kit.useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Board } = await import("./CrewBoard.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewmateKey } = await import("#lib/crew/crewmateKey.ts");

const mate = (id, name) => ({ id, name, role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 });
let done;
beforeEach(() => {
	localStorage.removeItem("crew-board-filters");
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [mate("z", "Zoro"), mate("d", "Dora")], ok: true },
	];
	crew.boardTasks = new Map();
});
afterEach(() => {
	done?.();
	done = undefined;
});
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));

test("an empty board says there are no tasks without naming a crewmate", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Board, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	await settle();
	expect(target.querySelector(".board-empty")?.textContent).toMatch(/No tasks yet/);
	expect(target.textContent).not.toContain("Zoro");
	expect(target.textContent).not.toContain("Dora");
});

// Regression: picture 86, empty columns took half the board.
test("an empty column narrows to a strip with its name only while another column has cards", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Board, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	await settle();
	expect(target.querySelectorAll(".column.strip")).toHaveLength(0);
	crew.boardTasks = new Map([
		[crewmateKey("", "z"), [{ id: "t1", crewmate_id: "z", text: "x", state: "queued", created_at: 1 }]],
	]);
	await settle();
	const strips = [...target.querySelectorAll(".column.strip")];
	expect(strips.length).toBeGreaterThan(0);
	expect(target.querySelector('[data-col="queued"]').classList.contains("strip")).toBe(false);
	for (const s of strips) expect(s.querySelector(".col-label").textContent.trim()).not.toBe("");
});
