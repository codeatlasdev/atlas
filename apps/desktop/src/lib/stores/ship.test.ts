// @ts-nocheck bun test runtime types are not part of the app tsconfig
// One button commits, pushes and opens the pull request: on real git, with a stand-in for `gh`.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ship, shipFacts, stepsOf } from "./ship.ts";

let root: string;
let work: string;
let ghProtected = "";
let pr: { url: string; state: string } | undefined;
let createFails = false;
const ghCalls: string[][] = [];

const sh = (args: string[], cwd = work) => {
	const r = Bun.spawnSync(["git", ...args], { cwd });
	return { code: r.exitCode, stdout: r.stdout.toString(), stderr: r.stderr.toString() };
};
const run = async ([program, ...args]: string[]) => {
	if (program === "git") return sh(args);
	ghCalls.push(args);
	const out = (stdout: string, code = 0) => ({ code, stdout, stderr: code ? "gh said no" : "" });
	if (args[0] === "api")
		return out(args[1].includes("rules/") ? "0" : String(args[1].endsWith(`/${ghProtected}`)));
	if (args[1] === "view") return pr ? out(JSON.stringify(pr)) : out("", 1);
	return createFails ? out("", 1) : out("https://github.com/o/r/pull/7\n");
};
const log = (ref: string, cwd = work) => sh(["log", "--format=%s", ref], cwd).stdout.trim().split("\n");

beforeEach(() => {
	root = mkdtempSync(join(tmpdir(), "ship-"));
	work = join(root, "work");
	sh(["init", "--bare", "--initial-branch=main", "origin.git"], root);
	sh(["clone", join(root, "origin.git"), "work"], root);
	for (const [k, v] of [
		["user.email", "a@b.c"],
		["user.name", "A"],
		["commit.gpgsign", "false"],
	])
		sh(["config", k, v]);
	writeFileSync(join(work, "a.txt"), "one\n");
	sh(["add", "-A"]);
	sh(["commit", "-m", "first"]);
	sh(["push", "-u", "origin", "main"]);
	ghProtected = "";
	pr = undefined;
	createFails = false;
	ghCalls.length = 0;
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

const go = async (name = "", message = "add the coupon") => {
	const facts = (await shipFacts(run))!;
	const done = [];
	const ok = await ship(
		run,
		facts,
		name,
		async () => message,
		(d) => done.push(d),
	);
	return { facts, done, ok };
};

test("on main it makes a branch first and main never moves", async () => {
	writeFileSync(join(work, "b.txt"), "two\n");
	const { facts, done, ok } = await go("coupon");
	expect(stepsOf(facts)).toEqual(["branch", "commit", "push", "pr"]);
	expect(ok).toBe(true);
	expect(done.at(-1)).toEqual({ step: "pr", ok: true, detail: "https://github.com/o/r/pull/7" });
	expect(log("main")).toEqual(["first"]);
	expect(log("main", join(root, "origin.git"))).toEqual(["first"]);
	expect(log("coupon", join(root, "origin.git"))).toEqual(["add the coupon", "first"]);
});

test("a branch GitHub protects is not committed to either", async () => {
	sh(["switch", "-c", "release"]);
	ghProtected = "release";
	expect((await shipFacts(run))!.needsBranch).toBe(true);
	ghProtected = "";
	expect((await shipFacts(run))!.needsBranch).toBe(false);
});

test("a step that fails keeps the earlier ones, and again does only what is left", async () => {
	sh(["switch", "-c", "feat"]);
	writeFileSync(join(work, "b.txt"), "two\n");
	createFails = true;
	const first = await go();
	expect(first.done.map((d) => [d.step, d.ok])).toEqual([
		["commit", true],
		["push", true],
		["pr", false],
	]);
	expect(first.done.at(-1).detail).toBe("gh said no");
	createFails = false;
	const again = await go();
	expect(again.done.map((d) => d.step)).toEqual(["push", "pr"]);
	expect(log("feat")).toEqual(["add the coupon", "first"]);
});

test("only what is staged is committed when something is, and an open pull request is reused", async () => {
	sh(["switch", "-c", "feat"]);
	writeFileSync(join(work, "staged.txt"), "s\n");
	writeFileSync(join(work, "left.txt"), "l\n");
	sh(["add", "staged.txt"]);
	pr = { url: "https://github.com/o/r/pull/3", state: "OPEN" };
	const { facts, done } = await go();
	expect([facts.files, facts.all]).toEqual([1, false]);
	expect(done.at(-1).detail).toBe(pr.url);
	expect(ghCalls.some((a) => a[1] === "create")).toBe(false);
	expect(sh(["status", "--porcelain"]).stdout.trim()).toBe("?? left.txt");
});

test("with no branch name given, it is named after the message the agent wrote", async () => {
	writeFileSync(join(work, "b.txt"), "two\n");
	await go("", "Add the coupon field");
	expect(log("add-the-coupon-field", join(root, "origin.git"))).toEqual(["Add the coupon field", "first"]);
});

test("no commit message: nothing is committed or pushed", async () => {
	sh(["switch", "-c", "feat"]);
	writeFileSync(join(work, "b.txt"), "two\n");
	const { done, ok } = await go("", "");
	expect([ok, done.map((d) => [d.step, d.ok])]).toEqual([false, [["commit", false]]]);
	expect(log("feat")).toEqual(["first"]);
});
