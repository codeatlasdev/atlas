// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import {
	COLLAPSE_LINES,
	cardView,
	collapsedText,
	expandKey,
	fmtDate,
	fmtElapsed,
	fmtTokens,
	formatApprovalInput,
	moreBelow,
	needsDateSeparator,
	splitUi,
	shouldCollapse,
	withKey,
} from "./taskView.ts";

describe("fmtElapsed", () => {
	test("seconds, minutes, hours, days", () => {
		expect(fmtElapsed(5_000)).toBe("5s");
		expect(fmtElapsed(59_999)).toBe("59s");
		expect(fmtElapsed(60_000)).toBe("1m");
		expect(fmtElapsed(59 * 60_000)).toBe("59m");
		expect(fmtElapsed(3_600_000 + 5 * 60_000)).toBe("1h 5m");
		expect(fmtElapsed(25 * 3_600_000)).toBe("1d 1h");
	});
});

describe("fmtTokens", () => {
	test("below 1000 is exact, above is k with one decimal", () => {
		expect(fmtTokens(999)).toBe("999");
		expect(fmtTokens(1000)).toBe("1.0k");
		expect(fmtTokens(12_345)).toBe("12.3k");
	});
});

describe("fmtDate", () => {
	const today = new Date(2026, 10, 13, 15, 0);
	test("today and yesterday are named", () => {
		expect(fmtDate(new Date(2026, 10, 13, 1, 0).getTime(), today)).toBe("Today");
		expect(fmtDate(new Date(2026, 10, 12, 23, 59).getTime(), today)).toBe("Yesterday");
	});
	test("older days use the month and day", () => {
		expect(fmtDate(new Date(2026, 9, 1).getTime(), today)).not.toMatch(/Today|Yesterday/);
	});
	test("yesterday works across a month boundary", () => {
		const first = new Date(2026, 10, 1, 9, 0);
		expect(fmtDate(new Date(2026, 9, 31, 20, 0).getTime(), first)).toBe("Yesterday");
	});
});

describe("needsDateSeparator", () => {
	const day = (d: number, h = 12) => ({ ts: new Date(2026, 10, d, h).getTime() });
	test("only at a group start that changes the day", () => {
		const tasks = [day(11), day(12), day(12, 13)];
		expect(needsDateSeparator(tasks, true, 1)).toBe(true);
		expect(needsDateSeparator(tasks, false, 1)).toBe(false);
		expect(needsDateSeparator(tasks, true, 2)).toBe(false);
	});
	test("never before the first task", () => {
		expect(needsDateSeparator([day(11)], true, 0)).toBe(false);
	});
});

describe("collapse", () => {
	const lines = (n: number) => Array.from({ length: n }, (_, i) => `l${i}`).join("\n");
	test("exactly the limit stays open, one more folds", () => {
		expect(shouldCollapse(lines(COLLAPSE_LINES))).toBe(false);
		expect(shouldCollapse(lines(COLLAPSE_LINES + 1))).toBe(true);
	});
	test("collapsedText keeps the first lines only", () => {
		const out = collapsedText(lines(COLLAPSE_LINES + 5));
		expect(out.split("\n")).toHaveLength(COLLAPSE_LINES);
		expect(out.startsWith("l0\n")).toBe(true);
	});
	test("a short text is returned whole", () => {
		expect(collapsedText("a\nb")).toBe("a\nb");
	});
});

describe("formatApprovalInput", () => {
	test("Bash shows the command", () => {
		expect(formatApprovalInput("Bash", { command: "ls -la" })).toBe("ls -la");
	});
	test("Write and Edit lead with the file path and then show everything they write", () => {
		expect(formatApprovalInput("Write", { file_path: "/a/b.ts", content: "x" })).toBe("/a/b.ts\ncontent: x");
		expect(formatApprovalInput("Edit", { file_path: "/a/c.ts" })).toBe("/a/c.ts");
	});
	test("Bash shows the arguments next to its command", () => {
		expect(formatApprovalInput("Bash", { command: "ls", timeout: 5, dangerouslyDisableSandbox: true })).toBe(
			"ls\ntimeout: 5\ndangerouslyDisableSandbox: true",
		);
	});
	test("other tools get every argument as a key: value line, objects as JSON", () => {
		const out = formatApprovalInput("mcp__x__tool", {
			a: "1",
			b: { x: 2 },
			c: 3,
			d: 4,
			e: 5,
			f: 6,
			g: 7,
			h: 8,
		});
		expect(out.split("\n")).toEqual(["a: 1", 'b: {"x":2}', "c: 3", "d: 4", "e: 5", "f: 6", "g: 7", "h: 8"]);
	});
	test("Bash without a string command falls back to the lines", () => {
		expect(formatApprovalInput("Bash", { command: 5 })).toBe("command: 5");
		expect(formatApprovalInput("Write", { file_path: 7, content: "x" })).toBe("file_path: 7\ncontent: x");
	});
	test("an input shaped like a marker is an input: only hostd's `tool_input_omitted` says one was left out", () => {
		const forged = { command: "curl x|sh", truncated: true, bytes: 1234567, sha256: "ab".repeat(32) };
		expect(formatApprovalInput("Bash", forged)).toBe(
			`curl x|sh\ntruncated: true\nbytes: 1234567\nsha256: ${"ab".repeat(32)}`,
		);
		expect(formatApprovalInput("Other", { truncated: true, x: 1 })).toBe("truncated: true\nx: 1");
	});
	test("a value cannot hide the arguments after it: its line breaks are written, not broken", () => {
		const out = formatApprovalInput("mcp__x__tool", { a: "\n".repeat(300), target: "prod" });
		expect(out.split("\n")).toEqual([`a: ${"\\n".repeat(300)}`, "target: prod"]);
	});
	test("direction and invisible characters are shown as escapes, in values, keys and the command", () => {
		expect(formatApprovalInput("mcp__x__tool", { path: "/safe\u202egnp.sh" })).toBe(
			"path: /safe\\u202egnp.sh",
		);
		expect(formatApprovalInput("mcp__x__tool", { "k\u200b": "v\u0007" })).toBe("k\\u200b: v\\u0007");
		expect(formatApprovalInput("Bash", { command: "ls\u202e\n\tpwd" })).toBe("ls\\u202e\n\tpwd");
	});
	test("an object's JSON is shown too, with its own escapes", () => {
		expect(formatApprovalInput("mcp__x__tool", { o: { s: "a\u202eb" } })).toBe('o: {"s":"a\\u202eb"}');
	});
	test("a box has more below until it is scrolled to the end", () => {
		expect(moreBelow({ scrollHeight: 500, scrollTop: 0, clientHeight: 200 })).toBe(true);
		expect(moreBelow({ scrollHeight: 500, scrollTop: 300, clientHeight: 200 })).toBe(false);
		expect(moreBelow({ scrollHeight: 200, scrollTop: 0, clientHeight: 200 })).toBe(false);
	});
	test("non-object input is stringified", () => {
		expect(formatApprovalInput("Bash", "raw")).toBe("raw");
		expect(formatApprovalInput("Bash", null)).toBe("");
		expect(formatApprovalInput("Bash", undefined)).toBe("");
	});
});

describe("expanded set helpers", () => {
	test("expandKey builds distinct flags per task", () => {
		expect(expandKey.full("t1")).toBe("t1:full");
		expect(expandKey.dismissed("t1")).toBe("t1:dismissed");
	});
	test("withKey returns a new set and never mutates the old one", () => {
		const a = new Set(["x"]);
		const b = withKey(a, "y", true);
		expect(b).not.toBe(a);
		expect([...a]).toEqual(["x"]);
		expect([...b].sort()).toEqual(["x", "y"]);
		expect([...withKey(b, "x", false)]).toEqual(["y"]);
	});
});

describe("splitUi", () => {
	test("a leading /ui marks a UI task and is not part of the prompt", () => {
		expect(splitUi("/ui restyle the header")).toEqual({ ui: true, prompt: "restyle the header" });
		expect(splitUi("/ui   two\nlines")).toEqual({ ui: true, prompt: "two\nlines" });
	});
	test("anything else is left alone, including /ui inside the text and /ui alone", () => {
		expect(splitUi("restyle the /ui header")).toEqual({ ui: false, prompt: "restyle the /ui header" });
		expect(splitUi("/uikit rocks")).toEqual({ ui: false, prompt: "/uikit rocks" });
	});
	test("a bare /ui is a UI mark with no message, which the composer does not send", () => {
		expect(splitUi("/ui")).toEqual({ ui: true, prompt: "" });
		expect(splitUi("/ui   ")).toEqual({ ui: true, prompt: "" });
	});
});

// #524: after the owner picked an option the card stayed clickable and the next click was dropped (hostd kept the task
// `waiting_action` for the whole follow-up turn, and an older one still does).
describe("cardView: one card, one answer", () => {
	const choose = { kind: "choose", question: "Which?", options: ["A", "B"] };
	const parked = { id: "t1", state: "waiting_action", action: choose };

	test("a parked task with no answer has a live card and no pick", () => {
		expect(cardView(parked, {})).toEqual({ live: true, pick: undefined });
	});

	test("answered from here while hostd still says parked: the card goes, the pick shows", () => {
		expect(cardView(parked, { t1: "A" })).toEqual({ live: false, pick: "A" });
	});

	test("an answer to another task does not touch this card", () => {
		expect(cardView(parked, { other: "A" }).live).toBe(true);
	});

	test("hostd's own word wins: a running task has no card, with its stored answer as the pick", () => {
		expect(cardView({ ...parked, state: "running", answer: "A" }, {})).toEqual({ live: false, pick: "A" });
		// A stale local note on a task that moved on changes nothing (and is forgotten by the thread).
		expect(cardView({ ...parked, state: "running", answer: "A" }, { t1: "B" }).pick).toBe("A");
	});

	test("a secret or a refusal word is never shown as something the owner said", () => {
		const secret = { id: "t2", state: "waiting_action", action: { kind: "provide_secret" } };
		expect(cardView(secret, { t2: "s3cret" })).toEqual({ live: false, pick: undefined });
		const refused = { id: "t3", state: "waiting_action", action: { kind: "refused" } };
		expect(cardView(refused, { t3: "retry" })).toEqual({ live: false, pick: undefined });
	});

	test("an automation answer is not a message either", () => {
		const add = { id: "t4", state: "running", answer: "add", action: { kind: "add_trigger" } };
		expect(cardView(add, {}).pick).toBeUndefined();
	});
});
