// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { m } from "#lib/i18n/m.ts";
import { inLocale } from "../../../test/locale.ts";

// Incident (maintainer screenshot, 2026-11-15): a toast sat on the open "Getting started" card. The card is a
// corner card now: a toast folds it to its header (title + progress), it opens again when the corner is free, and
// the header is a real button. Real Checklist, real column, real coordinator.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Kbd");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/ChecklistCornerHarness.svelte");
const { corner } = await import("#lib/shell/corner.svelte.ts");
const { onboarding } = await import("./state.svelte.ts");

let done;
let h;
const realMatchMedia = window.matchMedia;
beforeEach(() => {
	window.matchMedia = (q) => ({
		matches: q.includes("reduce"),
		addEventListener() {},
		removeEventListener() {},
		media: q,
	});
	onboarding.loaded = true;
	onboarding.state = { done: true, toured: true, checklist: { done: ["project"], dismissed: false } };
	const target = document.createElement("div");
	document.body.append(target);
	h = flushSync(() => mount(Harness, { target }));
	done = () => (unmount(h), target.remove());
});
afterEach(() => {
	done?.();
	corner.reset();
	window.matchMedia = realMatchMedia;
});

const settle = async () => (
	flushSync(),
	await tick(),
	await new Promise((r) => setTimeout(r, 30)),
	flushSync()
);
const card = () => document.querySelector('#atlas-corner [aria-label="Getting started"]');
const head = () => card().querySelector("button[aria-expanded]");
const items = () => card().querySelectorAll("ul li");

test("the checklist is a named complementary card with its items and a progress header", async () => {
	await settle();
	expect(card().getAttribute("role")).toBe("complementary");
	expect(items()).toHaveLength(6);
	expect(head().getAttribute("aria-expanded")).toBe("true");
	expect(head().textContent).toContain("1/6");
	expect(card().querySelector('button[aria-label="Dismiss checklist"]')).not.toBeNull();
});

test("a toast folds it to the header, and it opens again when the toast is gone", async () => {
	await settle();
	h.toast(true);
	await settle();
	expect(items()).toHaveLength(0);
	expect(head().getAttribute("aria-expanded")).toBe("false");
	expect(head().textContent).toContain("Getting started");
	expect(head().textContent).toContain("1/6");
	h.toast(false);
	await settle();
	expect(items()).toHaveLength(6);
});

test("one the user closed by hand stays closed after the toast leaves", async () => {
	await settle();
	head().click();
	await settle();
	expect(items()).toHaveLength(0);
	h.toast(true);
	await settle();
	h.toast(false);
	await settle();
	expect(items()).toHaveLength(0);
	expect(head().getAttribute("aria-expanded")).toBe("false");
});

test("Esc on the open card folds it; the choice is remembered", async () => {
	await settle();
	card().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
	await settle();
	expect(items()).toHaveLength(0);
	expect(localStorage.getItem("atlas.checklistOpen")).toBe("0");
});

// Two cards at once covered a quarter of the window (#1439).
test("a suggestion asks alone, and the checklist comes back as it was once it is answered", async () => {
	const shown = () =>
		[...document.querySelectorAll("#atlas-corner [data-corner-card]")].map((c) => c.dataset.cornerCard);
	await settle();
	h.suggestion(true);
	await settle();
	expect(shown()).toEqual(["tip"]);
	h.suggestion(false);
	await settle();
	expect(shown()).toEqual(["checklist"]);
	expect(items()).toHaveLength(6);
});

// The labels come from getters on the checklist data: an open card must change language with the setting, no reload.
test("the open card changes language live: title, close button and every item", async () => {
	await settle();
	expect(card()).not.toBeNull();
	await inLocale("pt-BR", async () => {
		await settle();
		const pt = document.querySelector(
			`#atlas-corner [aria-label="${m.onboarding_checklist_getting_started()}"]`,
		);
		expect(pt).not.toBeNull();
		expect(pt.querySelector("button[aria-expanded]").textContent).toContain(
			m.onboarding_checklist_getting_started(),
		);
		expect(
			pt.querySelector(`button[aria-label="${m.onboarding_checklist_dismiss_checklist()}"]`),
		).not.toBeNull();
		const labels = [...pt.querySelectorAll("ul li")].map((li) => li.querySelector(".label").textContent);
		expect(labels).toEqual([
			m.onboarding_checklist_item_project(),
			m.onboarding_checklist_item_stack(),
			m.onboarding_checklist_item_terminal(),
			m.onboarding_checklist_item_agent(),
			m.onboarding_checklist_item_palette(),
			m.onboarding_checklist_item_file(),
		]);
	});
	await settle();
	expect(head().textContent).toContain("Getting started");
});

// Regression #1525: a step pressed from the Agents view or above Settings did its work where nobody could see it.
test("a step shows where it happens: the project's page, with Settings out of the way", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const { updates } = await import("#lib/stores/updates.svelte.ts");
	ws.view = "agents";
	updates.open = true;
	await settle();
	// "Add a project", the one step that needs nothing first.
	onboarding.state = { done: true, toured: true, checklist: { done: [], dismissed: false } };
	await settle();
	card().querySelector("ul button").click();
	await settle();
	expect([ws.view, updates.open]).toEqual(["worktree", false]);
});
