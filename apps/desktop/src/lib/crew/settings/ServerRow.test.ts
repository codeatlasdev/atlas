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
/** An update waits for this before it ends, or fails with `failure`. */
let hold: Promise<void> | null = null;
let failure = "";
/** `info` waits for this before it answers. */
let asked: Promise<void> | null = null;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Args) => {
		calls.push({ cmd, args: a });
		if (cmd === "crew_server_units") return staleUnits;
		if (cmd === "system_info") return { app: { version: "1.5.0-alpha.28" }, cli: {} };
		if (cmd === "host_call" && a.cmd === "info") await asked;
		if (cmd === "host_call" && a.cmd === "info")
			return serverVersion ? { version: serverVersion, caps: [] } : {};
		if (cmd === "crew_server_update") {
			for (const line of ["step: download", "step: swap"])
				lineHandler?.({ payload: { line, is_err: false } });
			await hold;
			if (failure) throw failure;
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
const { keptUpdates, rollbackPoints } = await import("#lib/crew/access/serverUpdate.svelte.ts");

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
	hold = null;
	failure = "";
	asked = null;
	updates.info = { app: { version: "1.5.0-alpha.28" }, cli: {} };
	delete rollbackPoints[HOST];
	delete keptUpdates[HOST];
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
/** The version under each end of the line. */
const versions = (root: ParentNode) =>
	["app-version", "server-version"].map((id) => root.querySelector(`[data-testid=${id}]`).textContent.trim());
const headline = (root: ParentNode) => root.querySelector("h2").textContent.trim();
const button = (root: ParentNode, text: string) =>
	[...root.querySelectorAll("button")].find((b) => b.textContent.trim() === text);

test("an older server says so, with both versions, and offers the update to this app's version", async () => {
	const t = await render();
	expect(versions(t)).toEqual(["1.5.0-alpha.28", "1.5.0-alpha.25"]);
	expect(headline(t)).toBe("srv has an update");
	expect(button(t, "Update to 1.5.0-alpha.28")).toBeTruthy();
});

test("an up to date server has nothing to update; a newer one says to update the app instead", async () => {
	serverVersion = "1.5.0-alpha.28";
	let t = await render();
	expect(headline(t)).toBe("srv is up to date");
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
	expect(versions(t)[1]).toBe("Unknown");
	expect(headline(t)).toBe("Can't read the version");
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
	expect(headline(t)).toBe("srv is not answering");
	expect(t.textContent).toContain("Check that it is on");
	expect(button(t, "Update to 1.5.0-alpha.28")).toBeUndefined();
});

async function until(t: HTMLElement, words: string) {
	for (let i = 0; i < 40 && !t.textContent.includes(words); i++) {
		await new Promise((r) => setTimeout(r, 25));
		await settle();
	}
}

test("Update asks first, then ends on 'Updated to' on the page and offers the roll back", async () => {
	const t = await render();
	button(t, "Update to 1.5.0-alpha.28").click();
	await settle();
	const sheet = document.querySelector("dialog");
	expect(sheet.textContent).toContain("Update srv");
	expect(sheet.textContent).toContain("Crewmates keep their memory, tasks and settings");
	expect(sheet.textContent).toContain("Pause the crew while updating");
	expect(calls.some((c) => c.cmd === "crew_server_update")).toBe(false);
	button(sheet, "Update now").click();
	await until(t, "Updated to");
	expect(calls.find((c) => c.cmd === "crew_server_update").args).toEqual({
		target: "ubuntu@srv",
		port: null,
	});
	expect(t.textContent).toContain("Updated to 1.5.0-alpha.28");
	expect(headline(t)).toBe("srv is up to date");
	expect(button(t, "Roll back to 1.5.0-alpha.25")).toBeTruthy();
});

// Seen on a real instance: "not answering" under a header that said "Connecting…".
test("a server still being connected to is being checked, not 'not answering'", async () => {
	server({ ok: false, conn: "loading" });
	const t = await render();
	expect(headline(t)).toBe("Checking srv");
	expect(button(t, "Retry")).toBeUndefined();
});

// Until hostd answers, the page is not the page of a version nobody can read.
test("before the server says its version the page says it is checking", async () => {
	const answer = Promise.withResolvers<void>();
	asked = answer.promise;
	const t = await render();
	expect(headline(t)).toBe("Checking srv");
	answer.resolve();
	await settle();
	expect(headline(t)).toBe("srv has an update");
});

// Regression (#1526): the update ran inside a dialog and the page only counted seconds.
test("while an update runs the page shows its step, and leaving and coming back shows the same run", async () => {
	const release = Promise.withResolvers<void>();
	hold = release.promise;
	let t = await render();
	button(t, "Update to 1.5.0-alpha.28").click();
	await settle();
	button(document, "Update now").click();
	await until(t, "Installing and restarting");
	const current = () => t.querySelector('[aria-current="step"]').textContent.trim();
	expect(headline(t)).toBe("Updating srv");
	expect(current()).toBe("Installing and restarting");
	expect(t.textContent).toContain("You can leave this page");
	done();
	t = await render();
	expect(current()).toBe("Installing and restarting");
	expect(button(t, "Update to 1.5.0-alpha.28")).toBeUndefined();
	release.resolve();
	await until(t, "Updated to");
});

test("a failed update says why on the page and offers to try again", async () => {
	failure = "ssh: connection refused";
	const t = await render();
	button(t, "Update to 1.5.0-alpha.28").click();
	await settle();
	button(document, "Update now").click();
	await until(t, "connection refused");
	expect(headline(t)).toBe("The update failed");
	expect(button(t, "Retry")).toBeTruthy();
});

// Regression (audit 1.5.0-alpha.32, L5-039): a server at this app's version but with unit files of an older install
// failed every task while the row said "Up to date".
test("a current server whose system files are older offers the update, and is up to date once it ran", async () => {
	serverVersion = "1.5.0-alpha.28";
	staleUnits = true;
	const t = await render();
	expect(headline(t)).toBe("srv has an update");
	expect(calls.find((c) => c.cmd === "crew_server_units").args).toEqual({ target: "ubuntu@srv", port: null });
	button(t, "Update the server files").click();
	await settle();
	button(document, "Update now").click();
	await settle();
	await until(t, "Updated to");
	expect(calls.some((c) => c.cmd === "crew_server_update")).toBe(true);
	expect(headline(t)).toBe("srv is up to date");
});

// Regression: after a failed update on a server that stopped answering, Retry was drawn disabled with no reason.
test("a failed update on a server that stopped answering says why and keeps a button that can be pressed", async () => {
	failure = "ssh: connection reset";
	const t = await render();
	button(t, "Update to 1.5.0-alpha.28").click();
	await settle();
	button(document, "Update now").click();
	await until(t, "connection reset");
	server({ ok: false });
	await settle();
	expect(t.textContent).toContain("srv is not answering");
	expect(button(t, "Retry").disabled).toBe(false);
});
