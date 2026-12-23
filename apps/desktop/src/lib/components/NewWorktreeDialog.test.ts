// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// Flow audit, rows 4, 5 and 8: the name and the agent prompt were wiped by a project refresh, by a failed create, by
// Escape or a click outside; and Cancel during the GitHub issue read still created the worktree.
let calls = [];
let script = () => ({});
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push(cmd === "host_call" ? args.cmd : cmd);
		return script(cmd, args);
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (
	await import("../../../test/uiKit.ts")
).useRealKit("Button", "Checkbox", "Dialog", "TextField", "TextArea");
const { flushSync, mount, unmount } = await import("svelte");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { worktrees } = await import("#lib/stores/worktrees.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { host } = await import("#lib/host.ts");
const { default: NewWorktreeDialog } = await import("./NewWorktreeDialog.svelte");

const exec = host.exec;
let app;
beforeEach(() => {
	calls = [];
	script = () => ({});
	store.projects = [{ id: "a", root: "/repo", name: "repo" }];
	app = mount(NewWorktreeDialog, { target: document.body });
	worktrees.newDialog.open = true;
	flushSync();
});
afterEach(() => {
	host.exec = exec;
	ask.current = null;
	worktrees.newDialog.open = false;
	flushSync();
	unmount(app);
	store.projects = [];
	document.body.innerHTML = "";
});

const name = () => document.querySelector("dialog input:not([type=checkbox]):not([role])");
const prompt = () => document.querySelector("dialog textarea");
const button = (text) =>
	[...document.querySelectorAll("dialog button")].find((b) => b.textContent.trim() === text);
function type(el, value) {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
}
const escape = () => {
	document
		.querySelector("dialog")
		.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
	flushSync();
};

test("a project refresh keeps what is typed", () => {
	type(name(), "fix login");
	type(prompt(), "a long prompt");
	store.projects = [...store.projects, { id: "b", root: "/repo-b", parent: "a" }];
	flushSync();
	expect([name().value, prompt().value]).toEqual(["fix login", "a long prompt"]);
});

test("a failed create brings the dialog back with what was typed", async () => {
	script = (cmd) => {
		if (cmd === "worktree_create") throw "gh: not logged in";
		return {};
	};
	type(name(), "fix login");
	type(prompt(), "a long prompt");
	button(m.git_create_pr_dialog_create()).click();
	await until(() => calls.includes("worktree_create") && worktrees.newDialog.open, "the dialog came back");
	flushSync();
	await until(() => prompt(), "its fields");
	expect([name().value, prompt().value]).toEqual(["fix login", "a long prompt"]);
});

test("Cancel while the GitHub issue is being read creates nothing", async () => {
	const read = Promise.withResolvers();
	host.exec = () => read.promise;
	type(name(), "https://github.com/o/r/issues/7");
	button(m.git_create_pr_dialog_create()).click();
	button(m.common_action_cancel()).click();
	flushSync();
	read.resolve({ code: 0, stdout: JSON.stringify({ title: "t", body: "b" }) });
	await read.promise;
	await new Promise((r) => setTimeout(r, 0));
	expect(calls).not.toContain("worktree_create");
});

test("Escape on a typed prompt asks before discarding, and keeps it unless the answer is yes", async () => {
	type(prompt(), "a long prompt");
	escape();
	await until(() => ask.current, "the question");
	expect(ask.current.title).toBe(m.workbench_ask_discard_title());
	ask.current.resolve(false);
	ask.current = null;
	await new Promise((r) => setTimeout(r, 0));
	flushSync();
	expect(worktrees.newDialog.open).toBe(true);
	expect(prompt().value).toBe("a long prompt");
	escape();
	await until(() => ask.current, "asked again");
	ask.current.resolve(true);
	await until(() => !worktrees.newDialog.open, "closed");
});

test("Escape on an untouched dialog closes at once", () => {
	escape();
	expect(ask.current).toBeNull();
	expect(worktrees.newDialog.open).toBe(false);
});
