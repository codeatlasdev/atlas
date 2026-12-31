// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A workspace.json that cannot be used must never keep the app from opening. Incident: `workspace_load` rejected on a
// file that was not valid JSON (a crash mid-write on an old build, a full disk, a hand edit), `ws.loaded` was never set,
// the ready gate never opened and the window sat on its loading state for good.
import { beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { inLocale } from "../../../test/locale.ts";

const calls: [string, unknown][] = [];
let handlers: Record<string, (args: unknown) => unknown> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: unknown) => {
		calls.push([cmd, args]);
		const h = handlers[cmd];
		if (!h) throw new Error(`unexpected invoke ${cmd}`);
		return h(args);
	},
}));
const listeners: Record<string, (e: { payload: unknown }) => unknown> = {};
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (ev: string, h: (e: { payload: unknown }) => unknown) => ((listeners[ev] = h), () => {}),
}));
const toasts: string[] = [];
await mockModule("@codeatlasdev/ui", () => ({
	toast: { error: (t: string) => toasts.push(t), info() {}, success() {} },
	setLocale() {},
}));
const realApi = await import("#lib/api.ts");
await mockModule("#lib/api.ts", () => ({ ...realApi, errText: String }));
await mockModule("#lib/errors/errors.svelte.ts", () => ({
	errors: { captureHost() {}, hostReachable() {} },
}));
const { WorkspacePersist } = await import("./workspacePersist.svelte.ts");
const { emptyDoc } = await import("./workspaceTypes.ts");

const target = () => ({
	doc: emptyDoc(),
	loaded: false,
	titles: {},
	exited: {},
	hostError: null,
	ptysKnown: false,
	syncPtys: async () => {},
});
const KEPT = "/home/u/.atlas/desktop/workspace.json.corrupt-1763500000000";
// The keys of `workspace::WorkspaceLoad` / `Recovered` (crates/atlas-desktop/src/workspace.rs pins the same shapes).
const recovered = (o = {}) => ({
	path: "/home/u/.atlas/desktop/workspace.json",
	kept: KEPT,
	error: null,
	...o,
});
const load = (doc, rec = null) => ({ doc, recovered: rec });

beforeEach(() => {
	calls.length = 0;
	toasts.length = 0;
	handlers = {};
});

async function boot(result: unknown) {
	handlers.workspace_load = () => result;
	handlers.workspace_save = () => null;
	const ws = target();
	const persist = new WorkspacePersist(ws);
	await persist.init();
	return Object.assign(ws, { saving: persist.saving });
}

test("a file Rust set aside (invalid JSON, an empty file): the store loads empty, saves, and says where the old file is", async () => {
	const ws = await boot(load(null, recovered()));
	expect(ws.loaded).toBe(true);
	expect(ws.doc).toEqual(emptyDoc());
	expect(ws.saving).toBe(true);
	expect(toasts).toHaveLength(1);
	expect(toasts[0]).toContain(KEPT);
});

test("a missing file is a first run: loaded, empty, no notice, nothing set aside", async () => {
	const ws = await boot(load(null));
	expect(ws.loaded).toBe(true);
	expect(ws.doc).toEqual(emptyDoc());
	expect(ws.saving).toBe(true);
	expect(toasts).toEqual([]);
});

test("a valid document is used as it is", async () => {
	const saved = {
		...emptyDoc(),
		selected: "w1",
		worktrees: [{ id: "w1", repoId: "w1", path: "/p", name: "p", isMain: true }],
	};
	const ws = await boot(load(saved));
	expect(ws.doc).toEqual(saved);
	expect(toasts).toEqual([]);
});

test("a file from a newer Atlas is reported as that, and this session does not save over it", async () => {
	const ws = await boot(load(null, recovered({ kept: null, error: "version 2", newer: true })));
	expect(ws.saving).toBe(false);
	expect(toasts).toHaveLength(1);
	expect(toasts[0]).toContain("newer Atlas");
});

// The old file is still where it was (a permissions or I/O failure): never save over it.
test("a file that could not be set aside is reported, and this session does not save over it", async () => {
	const ws = await boot(load(null, recovered({ kept: null, error: "Permission denied (os error 13)" })));
	expect(ws.loaded).toBe(true);
	expect(ws.doc).toEqual(emptyDoc());
	expect(ws.saving).toBe(false);
	expect(toasts).toHaveLength(1);
	expect(toasts[0]).toContain("Permission denied");
	expect(toasts[0]).toContain("/home/u/.atlas/desktop/workspace.json");
});

test("a load that fails outright (the command itself rejects) still opens the app, without saving", async () => {
	handlers.workspace_save = () => null;
	handlers.workspace_load = () => {
		throw new Error("ipc down");
	};
	const ws = target();
	const persist = new WorkspacePersist(ws);
	await persist.init();
	expect(ws.loaded).toBe(true);
	expect(persist.saving).toBe(false);
	expect(toasts).toHaveLength(1);
	expect(toasts[0]).toContain("ipc down");
});

// The sentence of a coded `host://error` is written from the messages that load on demand: the event waits for them.
const closed = { code: "hostd.closed", message: "The terminal host closed the connection" };
// The listener's own promise, not a guessed delay: on a loaded machine the messages take longer than any sleep.
const emit = (event: string, payload: unknown) => listeners[event]({ payload });

test("a coded host error is shown in the app's language, not as the English of the wire", async () => {
	const ws = await boot(load(emptyDoc()));
	await inLocale("pt-BR", () => emit("host://error", closed));
	expect(ws.hostError).toBeTruthy();
	expect(ws.hostError).not.toBe(closed.message);
});

test("a reconnect that lands while an error waits for its messages is not undone by the error", async () => {
	const ws = await boot(load(emptyDoc()));
	const error = emit("host://error", closed);
	emit("host://reconnected", { host: "local" });
	await error;
	expect(ws.hostError).toBeNull();
});

// The save command runs off the main thread, where two in flight could land in either order.
test("one save at a time: what changed while one was writing is sent once, after it", async () => {
	const sent: unknown[] = [];
	const release: (() => void)[] = [];
	handlers.workspace_save = ({ doc }) => {
		// An earlier test's debounced autosave of an empty workspace may still fire.
		if (!doc.selected) return;
		sent.push(doc.selected);
		return new Promise<void>((done) => release.push(done));
	};
	// No `init`: its autosave would be a second source of writes.
	const persist = new WorkspacePersist(target());
	for (const selected of ["a", "b", "c"]) persist.write(JSON.stringify({ ...emptyDoc(), selected }));
	expect(sent).toEqual(["a"]);
	release[0]!();
	// Every microtask of the writer runs before the next macrotask.
	await new Promise((turn) => setTimeout(turn));
	expect(sent).toEqual(["a", "c"]);
});
