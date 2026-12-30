// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The answer of `mail_crew_sees` for a server joined only by invite (STEP5B-WIRE): words, and nothing to press.
const called = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		called.push(a?.cmd ?? cmd);
		return {
			project: "github.com/acme/shop",
			on: true,
			servers: [{ server: "n1", name: "crew-01", on: true, why: "no_link" }],
		};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Dialog", "Switch", "Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: CrewSeesDialog } = await import("./CrewSeesDialog.svelte");
const { crewSees } = await import("./crewSees.svelte.ts");

test("a server with no link says how to link it, and the app enrolls nothing by itself", async () => {
	await crewSees.load("/p/shop");
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(CrewSeesDialog, { target, props: { dir: "/p/shop", onclose: () => {} } }),
	);
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
	expect(document.body.textContent).toContain("atlas machine share");
	expect(document.querySelector('[role="switch"]').disabled).toBe(true);
	expect([...document.querySelectorAll("button")].map((b) => b.textContent)).not.toContain(
		"Link this computer to crew-01",
	);
	expect(called).not.toContain("computer_allow");
	unmount(app);
	target.remove();
});
