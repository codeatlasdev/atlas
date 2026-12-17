// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The look editor keeps its dialog until the look is saved: a refused save keeps the edit and says why.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Dialog",
	"Tooltip",
	"Button/IconButton",
	"Tabs/Tabs",
	"Tabs/TabsList",
	"Tabs/TabsTrigger",
	"Tabs/TabsContent",
);
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: CrewmateEditor } = await import("./CrewmateEditor.svelte");
const { defaultLook } = await import("#lib/crew/look.ts");

let done: () => void;
afterEach(() => done?.());

const button = (text: string) =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

test("Save waits for the save, shows its failure inside the dialog, and closes once it works", async () => {
	let outcome: "fail" | "ok" = "fail";
	let release: () => void;
	const saves: unknown[] = [];
	const state = { open: true };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewmateEditor, {
			target,
			props: {
				get open() {
					return state.open;
				},
				set open(v) {
					state.open = v;
				},
				look: defaultLook("x"),
				seed: "x",
				onsave: (look) => {
					saves.push(look);
					return new Promise<void>((resolve, reject) => {
						release = () => (outcome === "ok" ? resolve() : reject(new Error("ssh: connection reset")));
					});
				},
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	await until(() => (flushSync(), button("Randomize")), "the editor");
	button("Randomize").click();
	flushSync();
	button("Save").click();
	await tick();
	expect(button("Saving…"), "Save shows it is working").toBeTruthy();
	expect(state.open).toBe(true);

	release();
	await until(() => (flushSync(), document.querySelector("[role=alert]")), "the failure");
	expect(document.querySelector("[role=alert]").textContent).toContain("connection reset");
	expect(state.open, "the edit is not lost").toBe(true);

	outcome = "ok";
	button("Save").click();
	await tick();
	release();
	await until(() => (flushSync(), state.open === false), "the dialog closing");
	expect(saves).toHaveLength(2);
});

function mountEditor(look, onsave) {
	const state = { open: true };
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewmateEditor, {
			target,
			props: {
				get open() {
					return state.open;
				},
				set open(v) {
					state.open = v;
				},
				look,
				seed: "x",
				onsave,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return state;
}

const byLabel = (label) => document.querySelector(`[aria-label="${label}"]`);

test("a colour painted on the hat saves as sparse paint, and undo takes it back to a look that needs no save", async () => {
	const saves = [];
	const look = { ...defaultLook("x"), hat: "straw" };
	mountEditor(look, (l) => void saves.push(l));
	await until(() => (flushSync(), document.querySelector('[role="tab"]')), "the tabs");
	expect(button("Save").disabled, "nothing changed yet").toBe(true);

	document.querySelector('[role="tab"][data-value="hat"]').click();
	await until(() => (flushSync(), byLabel("Hat: main color")), "the hat colours");
	byLabel("Hat: main color").querySelector('[aria-label="Gold"]').click();
	flushSync();
	expect(byLabel("Hat: main color").querySelector('[aria-checked="true"]').getAttribute("aria-label")).toBe(
		"Gold",
	);
	expect(button("Save").disabled).toBe(false);

	// Undo returns to the look that was opened: saving is off again and nothing is painted.
	byLabel("Undo").click();
	flushSync();
	expect(button("Save").disabled).toBe(true);
	expect(byLabel("Redo")).toBeTruthy();
	byLabel("Redo").click();
	flushSync();
	button("Save").click();
	await tick();
	await until(() => saves.length === 1, "the save");
	expect(saves[0].paint).toEqual({ hat: "#d6a84a" });
	expect(saves[0].hat).toBe("straw");
});

test("changing the hat keeps the colour painted on the hat, and a role kit brings its pieces in their own colours", async () => {
	const saves = [];
	mountEditor({ ...defaultLook("x"), hat: "straw" }, (l) => void saves.push(l));
	await until(() => (flushSync(), document.querySelector('[role="tab"]')), "the tabs");
	document.querySelector('[role="tab"][data-value="hat"]').click();
	await until(() => (flushSync(), byLabel("Hat: main color")), "the hat colours");
	byLabel("Hat: main color").querySelector('[aria-label="Gold"]').click();
	flushSync();
	[...document.querySelectorAll('[role="radio"]')].find((r) => r.textContent.trim() === "Crown").click();
	flushSync();
	button("Save").click();
	await until(() => saves.length === 1, "the save");
	expect(saves[0]).toMatchObject({ hat: "crown", paint: { hat: "#d6a84a" } });

	document.querySelector('[role="tab"][data-value="kits"]').click();
	await until(() => (flushSync(), [...document.querySelectorAll(".kit")].length > 0), "the kits");
	[...document.querySelectorAll(".kit")].find((k) => k.textContent.trim() === "Captain").click();
	flushSync();
	button("Save").click();
	await until(() => saves.length === 2, "the second save");
	expect(saves[1].hat).toBe("bicorne");
	expect("paint" in saves[1], "the kit's hat is not tinted by the last hat's paint").toBe(false);
});
