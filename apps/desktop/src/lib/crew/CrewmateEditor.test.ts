// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

// The look editor keeps its dialog until the look is saved: a refused save keeps the edit and says why.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Dialog");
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
