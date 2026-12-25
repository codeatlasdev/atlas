// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// A crew server's Server row: the real row and update sheet; only the IPC is a fake that answers `info` with the
// version the server runs and streams what `atlas crew update` prints.
type Args = Record<string, unknown>;
const calls: { cmd: string; args: Args }[] = [];
let serverVersion: string | null = "1.5.0-alpha.25";
let lineHandler;
/** Whether the server's unit files are older than its atlas (`crew_server_units`). */
let staleUnits = false;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Args) => {
		calls.push({ cmd, args: a });
		if (cmd === "crew_server_units") return staleUnits;
		if (cmd === "system_info") return { app: { version: "1.5.0-alpha.28" }, cli: {} };
		if (cmd === "host_call" && a.cmd === "info")
			return serverVersion ? { version: serverVersion, caps: [] } : {};
		if (cmd === "crew_server_update") {
			for (const line of ["step: download", "step: swap"])
				lineHandler?.({ payload: { line, is_err: false } });
			staleUnits = false;
			serverVersion = a.rollback ? "1.5.0-alpha.25" : "1.5.0-alpha.28";
			return null;
		}
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, cb) => {
		if (name === "crew://install-line") lineHandler = cb;
		return () => {};
	},
}));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../../test/uiKit.ts")
).useRealKit("Button", "Dialog", "Spinner", "Checkbox", "TextField", "Collapsible");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: ServerRow } = await import("./ServerRow.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { updates } = await import("#lib/stores/updates.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { rollbackPoints } = await import("#lib/crew/access/serverUpdate.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
const admin = { target: "ubuntu@srv" };
let done;
function server(over = {}) {
	crew.servers = [{ key: HOST, name: "srv", admin, crewmates: [], ok: true, ...over }];
}
beforeEach(() => {
	server();
	serverVersion = "1.5.0-alpha.25";
	staleUnits = false;
	updates.info = { app: { version: "1.5.0-alpha.28" }, cli: {} };
	delete rollbackPoints[HOST];
});
afterEach(() => {
	crewNav.closePanel();
	done?.();
	done = undefined;
	calls.length = 0;
	document.body.innerHTML = "";
});
async function settle() {
	for (let i = 0; i < 10; i++) await tick();
	flushSync();
}
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ServerRow, { target, props: { hostKey: HOST, name: "srv" } }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}
/** The label/value pairs of the status block, in the order shown. */
const facts = (root: ParentNode) =>
	Object.fromEntries(
		[...root.querySelectorAll("[data-testid=crew-server] dt")].map((dt) => [
			dt.textContent.trim(),
			dt.nextElementSibling.textContent.replace(/\s+/g, " ").trim(),
		]),
	);
const button = (root: ParentNode, text: string) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

test("an older server says so, with both versions, and offers the update to this app's version", async () => {
	const t = await render();
	expect(facts(t)).toEqual({
		"Server version": "1.5.0-alpha.25",
		"This app": "1.5.0-alpha.28",
		Status: "Online Update available",
	});
	expect(t.textContent).toContain("Update available");
	expect(button(t, "Update to 1.5.0-alpha.28")).toBeTruthy();
});

test("an up to date server has nothing to update; a newer one says to update the app instead", async () => {
	serverVersion = "1.5.0-alpha.28";
	let t = await render();
	expect(t.textContent).toContain("Up to date");
	expect(t.querySelector("button")).toBeNull();
	done();
	serverVersion = "1.6.0";
	t = await render();
	expect(t.textContent).toContain("Newer than this app");
	expect(t.textContent).toContain("Update Atlas Desktop");
	expect(t.querySelector("button")).toBeNull();
});

test("a server that does not report its version is 'Can't read the version', not up to date", async () => {
	serverVersion = null;
	const t = await render();
	expect(facts(t)["Server version"]).toBe("Unknown");
	expect(t.textContent).toContain("Can't read the version");
	expect(t.textContent).not.toContain("Up to date");
});

test("no admin address: the update is explained and not offered, with a way to set it", async () => {
	server({ admin: undefined });
	const t = await render();
	expect(t.textContent).toContain("Updating needs the admin address");
	// The row it points to is on another page: the text says where, never "below".
	expect(t.textContent).not.toContain("below");
	expect(t.textContent).toContain("Resources page");
	expect(button(t, "Update to 1.5.0-alpha.28").disabled).toBe(true);
	expect(button(t, "Set the address")).toBeTruthy();
});

test("Set the address goes to the browsers row of that server's Resources section", async () => {
	server({ admin: undefined });
	const t = await render();
	button(t, "Set the address").click();
	await settle();
	expect(crewNav.panel).toMatchObject({
		kind: "settings",
		hostKey: HOST,
		section: "resources",
		item: "crew-browsers",
	});
});

test("a server that went offline is explained and its update is disabled", async () => {
	const t = await render();
	server({ ok: false });
	await settle();
	expect(t.textContent).toContain("The server is offline");
	expect(button(t, "Update to 1.5.0-alpha.28").disabled).toBe(true);
});

test("Update opens the sheet, runs through the stages, ends on 'Updated to' and offers the roll back", async () => {
	const t = await render();
	button(t, "Update to 1.5.0-alpha.28").click();
	await settle();
	const sheet = document.querySelector("dialog");
	expect(sheet.textContent).toContain("Update srv");
	expect(sheet.textContent).toContain("Crewmates keep their memory, tasks and settings");
	expect(sheet.textContent).toContain("Pause the crew while updating");
	button(sheet, "Update now").click();
	await settle();
	for (let i = 0; i < 40 && !sheet.textContent.includes("Updated to"); i++) {
		await new Promise((r) => setTimeout(r, 25));
		await settle();
	}
	expect(calls.find((c) => c.cmd === "crew_server_update").args).toEqual({
		target: "ubuntu@srv",
		port: null,
	});
	expect(sheet.textContent).toContain("Updated to 1.5.0-alpha.28");
	expect(sheet.textContent).toContain("Checking that hostd answers");
	expect(t.textContent).toContain("Up to date");
	expect(button(t, "Roll back to 1.5.0-alpha.25")).toBeTruthy();
});

// Regression (audit 1.5.0-alpha.32, L5-039): a server at this app's version but with unit files of an older install
// failed every task while the row said "Up to date".
test("a current server whose system files are older offers the update, and is up to date once it ran", async () => {
	serverVersion = "1.5.0-alpha.28";
	staleUnits = true;
	const t = await render();
	expect(t.textContent).not.toContain("Up to date");
	expect(t.textContent).toContain("Needs update");
	expect(calls.find((c) => c.cmd === "crew_server_units").args).toEqual({ target: "ubuntu@srv", port: null });
	button(t, "Update the server files").click();
	await settle();
	button(document, "Update now").click();
	await settle();
	expect(calls.some((c) => c.cmd === "crew_server_update")).toBe(true);
	expect(t.textContent).toContain("Up to date");
});
