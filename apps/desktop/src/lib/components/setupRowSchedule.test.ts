// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({ status: null, output: "" }) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../test/uiKit.ts")).useRealKit("Popover", "Button", "Spinner");
const { flushSync, mount, unmount } = await import("svelte");
const { default: SetupRow } = await import("./SetupRow.svelte");

test("pressing the i beside the command says when setup runs", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(SetupRow, {
			target,
			props: { id: "p", setup: { command: "bun install", when: "lockfile", auto: false } },
		}),
	);
	try {
		expect(document.body.textContent).not.toContain("lockfile changes");
		target.querySelector("button.info").click();
		await until(() => document.body.textContent.includes("lockfile changes"), "the schedule");
	} finally {
		unmount(app);
		target.remove();
	}
});
