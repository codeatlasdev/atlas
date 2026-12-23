// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, beforeAll, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { b64encode } from "#lib/b64.ts";
import { host } from "#lib/host.ts";

/** The hosts the shell says are silent, and the page's `host://silent` listeners: the test plays the shell. */
let silentHosts: string[] = [];
const listeners: ((e: { payload: string[] }) => void)[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => (cmd === "host_silent" ? silentHosts : null),
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, handler) => {
		if (name === "host://silent") listeners.push(handler);
		return () => {};
	},
}));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { hostError } = await import("#lib/hostMessages.ts");
const answered = async (v) => {
	if (silentHosts.length) throw hostError({ code: "hostd.unanswered", message: "no answer" });
	return v;
};
const fake = {
	fsStat: () => answered({ kind: "file", size: 6, mtime: 1 }),
	fsRead: () => answered({ data: b64encode("hello\n"), truncated: false }),
	fsWatch: async () => {},
	fsUnwatch: async () => {},
};
const real: Record<string, unknown> = {};
beforeAll(() => {
	for (const k of Object.keys(fake)) real[k] = host[k];
	Object.assign(host, fake);
});
afterAll(() => {
	for (const [k, v] of Object.entries(real)) v === undefined ? delete host[k] : (host[k] = v);
});

const { flushSync, mount, unmount } = await import("svelte");
const { default: Editor } = await import("./Editor.svelte");

const until = async (cond, what) => {
	for (let i = 0; i < 400; i++) {
		flushSync();
		if (cond()) return;
		await new Promise((r) => setTimeout(r, 5));
	}
	throw new Error(`timed out waiting for ${what}\n${document.body.textContent}`);
};

// #1447: a file opened while the terminal host was silent kept the error after the host answered again.
test("a file the silent host could not give is loaded once it answers", async () => {
	silentHosts = ["local"];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Editor, { target, props: { worktreeId: "wt", path: "a.txt" } }));
	try {
		await until(() => target.textContent.includes("did not answer in time"), "the error");
		silentHosts = [];
		for (const h of listeners) h({ payload: [] });
		await until(() => target.querySelector(".cm-content")?.textContent === "hello", "the file");
		expect(target.textContent).not.toContain("did not answer");
	} finally {
		unmount(app);
		target.remove();
	}
});
