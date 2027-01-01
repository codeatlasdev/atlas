// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Typed text of a form that was never sent was gone after leaving its screen and coming back.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "TextField", "Tooltip", "Button/IconButton");

const { flushSync, mount, unmount } = await import("svelte");
const { default: SecretsPanel } = await import("./SecretsPanel.svelte");

let done;
afterEach(() => done?.());

function open(owner) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(SecretsPanel, {
			target,
			props: { hostKey: "ssh:u@box", owner, rows: [], onchange: () => {} },
		}),
	);
	done = () => (unmount(app), target.remove(), (done = undefined));
	return [...target.querySelectorAll("input")].filter((i) => i.type !== "checkbox");
}
const type = (input, value) => {
	input.value = value;
	input.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

test("a secret half typed is there again, each owner its own, and no storage holds it", () => {
	const typed = ["NPM_TOKEN", "s3cret-value", "to publish"];
	open({ crewmate: "a" }).forEach((input, i) => type(input, typed[i]));
	done();
	expect(open({ crewmate: "b" }).map((i) => i.value)).toEqual(["", "", ""]);
	done();
	expect(open({ crewmate: "a" }).map((i) => i.value)).toEqual(typed);
	expect(JSON.stringify([{ ...localStorage }, { ...sessionStorage }])).not.toContain("s3cret-value");
});
