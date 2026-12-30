// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The commit card on real git: it commits the files it lists and no other, under words about those files, and it can
// ship again (review of the joined app, faults 5 and 6 and the `git add -A` note).
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

let work: string;
let root: string;
const messages: string[] = [];
const events = {};
const git = (args, cwd = work) => {
	const r = Bun.spawnSync(["git", ...args], { cwd });
	return { code: r.exitCode, stdout: r.stdout.toString(), stderr: r.stderr.toString() };
};
const gh = (args) => {
	if (args[0] === "api") return { code: 0, stdout: "false" };
	if (args[1] === "view") return { code: 1, stdout: "" };
	return { code: 0, stdout: "https://github.com/o/r/pull/7\n" };
};
const b64 = (s = "") => Buffer.from(s).toString("base64");
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, a) => {
		if (cmd === "commit_msg_provider") return { state: "ready" };
		if (cmd === "commit_msg_generate") return "r1";
		if (cmd !== "host_call" || a.cmd !== "exec") return null;
		const [program, ...args] = a.args.argv;
		const r = program === "git" ? git(args, a.args.cwd) : gh(args);
		return { code: r.code, stdout: b64(r.stdout), stderr: b64(r.stderr) };
	},
	Channel: class {},
}));
tauriMock("@tauri-apps/api/event", () => ({
	// The agent answers each request with the next message.
	listen: async (name, f) => {
		events[name] = f;
		if (name.startsWith("commit-msg://"))
			setTimeout(() => f({ payload: { kind: "done", message: messages.shift() ?? "" } }), 0);
		return () => {};
	},
	emit: async () => {},
}));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Spinner", "Kbd");

const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/ShipHarness.svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { m } = await import("#lib/i18n/m.ts");

const saved = { ...ws.doc };
afterAll(() => Object.assign(ws.doc, saved));

let view;
let harness;
beforeEach(() => {
	root = mkdtempSync(join(tmpdir(), "ship-card-"));
	work = join(root, "work");
	git(["init", "--bare", "--initial-branch=main", "origin.git"], root);
	git(["clone", join(root, "origin.git"), "work"], root);
	for (const [k, v] of [
		["user.email", "a@b.c"],
		["user.name", "A"],
		["commit.gpgsign", "false"],
	])
		git(["config", k, v]);
	writeFileSync(join(work, "base.txt"), "base\n");
	git(["add", "-A"]);
	git(["commit", "-m", "first"]);
	git(["push", "-u", "origin", "main"]);
	git(["switch", "-c", "feat"]);
	Object.assign(ws.doc, { commitDrafts: {}, tabs: [], groups: [] });
	ws.doc.worktrees = [{ id: "w", repoId: "w", name: "w", path: work }];
	ws.doc.selected = "w";
	messages.length = 0;
});
afterEach(async () => {
	await unmount(view);
	document.body.innerHTML = "";
	localStorage.clear();
	rmSync(root, { recursive: true, force: true });
});

const write = (name, text = "x\n") => writeFileSync(join(work, name), text);
const show = () => {
	view = mount(Harness, { target: document.body });
	harness = view;
	flushSync();
};
const button = () =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.includes(m.git_ship_button()));
const ready = () => until(() => button() && !button().disabled, "the button");
const press = async () => {
	await ready();
	button().click();
};
const linked = () => until(() => document.body.textContent.includes("pull/7"), "the pull request's link");
const committed = () =>
	git(["log", "-1", "--name-only", "--format=%s"]).stdout.trim().split("\n").filter(Boolean);

test("the next commit is not written under the last generated message", async () => {
	write("one.txt");
	messages.push("add one", "add two");
	show();
	await press();
	await linked();
	// The box is free for the next work.
	expect(ws.doc.commitDrafts.w?.message ?? "").toBe("");
	write("two.txt");
	harness.moved();
	await press();
	await until(() => committed()[1] === "two.txt", "the second commit");
	expect(committed()).toEqual(["add two", "two.txt"]);
});

test("after one success, new changes can be shipped again", async () => {
	write("one.txt");
	messages.push("add one");
	show();
	await press();
	await linked();
	write("two.txt");
	harness.moved();
	await ready();
});

test("the files are named, one left out stays out, and a file that appeared since is not taken", async () => {
	write("mine.txt");
	write("other agent.txt");
	messages.push("add mine");
	show();
	await ready();
	expect(document.body.textContent).toContain("mine.txt");
	expect(document.body.textContent).toContain("other agent.txt");
	const box = [...document.querySelectorAll("input[type=checkbox]")].find((c) =>
		c.closest("label").textContent.includes("other agent.txt"),
	);
	box.click();
	flushSync();
	// Another agent writes in the same folder after the list was read.
	write("late.txt");
	await press();
	await linked();
	expect(committed()).toEqual(["add mine", "mine.txt"]);
	expect(git(["status", "--porcelain"]).stdout).toBe('?? late.txt\n?? "other agent.txt"\n');
});

test("a long list is folded, and opens", async () => {
	for (let i = 0; i < 9; i++) write(`f${i}.txt`);
	show();
	await ready();
	expect(document.querySelectorAll("input[type=checkbox]")).toHaveLength(6);
	[...document.querySelectorAll("button")].find((b) => b.textContent.includes("3")).click();
	flushSync();
	expect(document.querySelectorAll("input[type=checkbox]")).toHaveLength(9);
});
