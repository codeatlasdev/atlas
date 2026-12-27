// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import fixture from "../__fixtures__/machine-report.json";

// Regression: two registered folders with the same name, each running `web`, threw `each_key_duplicate` outside any
// error boundary and froze the window.
const owners = ["e1", "e2"].map((project_id) => ({
	kind: "service",
	name: "web",
	project: "app",
	outside: false,
	suspected: false,
	mem: 1 << 30,
	cpu: 0,
	stop: { kind: "service", project_id, service: "web" },
}));
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) =>
		cmd === "machine_report" ? fixture : cmd === "machine_why" ? { short: null, known: true, owners } : null,
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

await (await import("../../../test/uiKit.ts")).useRealKit("Button", "EmptyState", "Drawer", "Collapsible");
const { flushSync, mount, unmount } = await import("svelte");
const { machine } = await import("./machine.svelte.ts");
const { default: Body } = await import("./MachineDrawerBody.svelte");

let done;
afterAll(() => {
	done?.();
	machine.open = false;
	machine.report = null;
	machine.hygiene = null;
	machine.why = null;
	document.body.innerHTML = "";
});

test("services of two folders with one name are both listed", async () => {
	machine.open = true;
	await machine.refresh();
	await machine.refreshWhy();
	const target = document.body.appendChild(document.createElement("div"));
	const app = mount(Body, { target });
	done = () => unmount(app);
	flushSync();
	await new Promise((r) => setTimeout(r, 50));
	flushSync();
	expect(document.body.textContent.match(/web/g)?.length).toBeGreaterThanOrEqual(2);
});
