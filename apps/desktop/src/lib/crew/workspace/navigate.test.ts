// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");
const { crewNav, openNthCrewmate } = await import("./navigate.svelte.ts");

afterEach(() => {
	mock.restore();
	crewNav.closePanel();
	crewView.value = "chat";
	crew.focusTask = null;
});

// F1: every way into a crewmate (a row, the first mate, the palette, a board card, Needs you, the working strip) goes
// through `openChat`: the view is the chat whatever it was, a panel over it is gone, and the crewmate is selected.
test("openChat shows the chat from every view, drops a panel and selects the crewmate", async () => {
	const selected = [];
	spyOn(crew, "select").mockImplementation(async (h, id) => void selected.push([h, id]));
	for (const view of ["board", "organization", "chat"]) {
		crewView.value = view;
		crewNav.openProfile("h1", "c9");
		await crewNav.openChat("h1", "c1");
		expect(crewView.value).toBe("chat");
		expect(crewNav.panel).toBeNull();
	}
	expect(selected).toEqual(Array(3).fill(["h1", "c1"]));
});

test("a board card opens the chat at its task", async () => {
	spyOn(crew, "select").mockImplementation(async () => {});
	crewView.value = "board";
	await crewNav.openChat("h1", "c1", "task-7");
	expect(crew.focusTask).toBe("task-7");
	expect(crewView.value).toBe("chat");
});

test("profile and recruit are panels over the view; closing returns to it", () => {
	crewView.value = "organization";
	crewNav.openProfile("h1", "c1", "look");
	expect(crewNav.panel).toEqual({ kind: "profile", hostKey: "h1", crewmateId: "c1", focus: "look" });
	expect(crewView.value).toBe("organization");
	crewNav.openRecruit({ hostKey: "h1" });
	expect(crewNav.panel).toEqual({ kind: "recruit", hostKey: "h1" });
	crewNav.closePanel();
	expect(crewNav.panel).toBeNull();
	expect(crewView.value).toBe("organization");
});

// SN5: ⌘1…⌘9 used to select behind the Board, Needs you and Organization without showing the chat.
test("⌘n opens the n-th crewmate of the sidebar as its chat, from any view and over a panel", async () => {
	const selected = [];
	spyOn(crew, "select").mockImplementation(async (h, id) => void selected.push([h, id]));
	crew.sidebarOrder = [
		{ hostKey: "h1", crewmateId: "a" },
		{ hostKey: "h2", crewmateId: "b" },
		{ hostKey: "h1", crewmateId: "c" },
	];
	crewView.value = "board";
	crewNav.openProfile("h1", "z");
	await openNthCrewmate(2);
	expect(crewView.value).toBe("chat");
	expect(crewNav.panel).toBeNull();
	crewView.value = "organization";
	await openNthCrewmate("last");
	expect(crewView.value).toBe("chat");
	await openNthCrewmate(9);
	expect(selected).toEqual([
		["h2", "b"],
		["h1", "c"],
	]);
});

// ⇧⌘B picks the first crewmate when none is selected: the one open last has to be back before it looks.
test("showing the crewmates brings back the one that was open last", async () => {
	const { showView } = await import("#lib/crew/crewViews.ts");
	const restore = spyOn(crew, "restoreSelection").mockImplementation(async () => {});
	crew.selected = null;
	showView("chat");
	expect(restore).toHaveBeenCalled();
});
