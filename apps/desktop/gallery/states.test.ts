// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { destructive, judgeFrames, lines, transform } from "./states.ts";

const reply = { base: "main", files: [{ path: "a.ts", status: "modified", hunks: [] }], refs: ["main"] };

test("duplicate repeats a row in every list and changes nothing else", () => {
	const d = transform("duplicate", reply);
	expect(d.files.map((f) => f.path)).toEqual(["a.ts", "a.ts"]);
	expect(d.refs).toEqual(["main", "main"]);
	expect(d.base).toBe("main");
});

test("long stretches words and paths, never an enum the app switches on", () => {
	const d = transform("long", reply);
	expect(d.files[0].path.length).toBeGreaterThan(100);
	expect(d.files[0].status).toBe("modified");
});

test("empty empties the lists", () => {
	expect(transform("empty", reply)).toEqual({ base: "main", files: [], refs: [] });
});

test("destructive commands are read from their name and git argv", () => {
	expect(destructive("worktree_remove", { id: "x", force: true })).toBe(true);
	expect(destructive("git_run", { args: ["clean", "-fd"] })).toBe(true);
	expect(destructive("host_call", { cmd: "fs.delete" })).toBe(true);
	expect(destructive("git_run", { args: ["restore", "--staged", "--", "a"] })).toBe(false);
	expect(destructive("git_diff")).toBe(false);
	expect(destructive("crew_servers_take_removed")).toBe(false);
});

test("a frame run fails on a blank after content and on an anchor that moves", () => {
	const at = (x: number) => ({ content: true, anchors: { Save: [x, 0] as [number, number] } });
	const blank = { content: false, anchors: {} };
	expect(judgeFrames([blank, at(0), at(1)])).toEqual([]);
	expect(judgeFrames([at(0), blank]).map((f) => f.rule)).toEqual(["empty"]);
	expect(judgeFrames([at(0), at(40), at(40)]).map((f) => f.rule)).toEqual(["moved"]);
});

// A file's repeats live inside its text: a second `replace` line, port or action is legal and keys a row twice.
test("duplicate repeats the lines of a file that may repeat, empty empties it, the rest leave it alone", () => {
	const file = 'module x\nreplace a => ./a\nservices:\n  - "80:80"\n';
	expect(lines("duplicate", file)).toBe(
		'module x\nreplace a => ./a\nreplace a => ./a\nservices:\n  - "80:80"\n  - "80:80"\n',
	);
	expect(lines("empty", file)).toBe("");
	expect(lines("happy", file)).toBe(file);
});
