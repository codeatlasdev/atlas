// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { parseAttention } from "../attention.ts";
import { answerEntry, cancelTask, inPlaceValues, needsReview, taskPane } from "./attentionActions.ts";

const entry = (over) => ({
	id: "x",
	kind: "card",
	crewmateId: "c1",
	crewmateName: "Ana",
	taskId: "t1",
	since: 0,
	ageS: 0,
	answer: { via: "crewmate_action_answer", values: [] },
	...over,
});

const recorder = () => {
	const calls = [];
	return { calls, run: async (cmd, args) => void calls.push({ cmd, args }) };
};

// What hostd lists as answerable (`crew_attention`'s `answer`) decides which buttons a row gets: a button for an
// answer that widens what the crewmate may do without showing it (override a refusal, raise a budget) must not exist.
describe("which answers a row gives in place", () => {
	// A row said "Wants to run Bash" and offered Allow (#1537): people allowed what they could not read.
	const held = (tool_name, tool_input, over = {}) => ({
		req: "r1",
		tool_name,
		tool_input,
		pane_key: "crew:c1:t1",
		...over,
	});
	const call = entry({
		kind: "approval",
		tool: "Bash",
		answer: { via: "agent_approve", req: "r1", values: ["allow", "deny"] },
	});

	test("a call is allowed from the list only when its row shows all of what will run", () => {
		const push = held("Bash", { command: "git push origin main", description: "Push" });
		expect(inPlaceValues(call, push)).toEqual(["allow", "deny"]);
		expect(needsReview(call, push)).toBe(false);
	});

	test("a call the row cannot show whole is denied there, or read in the chat", () => {
		for (const pa of [
			// The list came before the crewmate it is about.
			undefined,
			held("Bash", { command: "git status\nrm -rf ~/work" }),
			held("Bash", { command: `echo ${"x".repeat(400)}` }),
			// Something beside the command changes how it runs.
			held("Bash", { command: "ls", dangerouslyDisableSandbox: true }),
			held("Bash", null, { tool_input_omitted: { bytes: 90_000, sha256: "ab" } }),
			held("Edit", { file_path: "src/cart.ts", old_string: "a", new_string: "b" }),
			held("mcp__stripe__refund", { charge: "ch_1" }),
		]) {
			expect(inPlaceValues(call, pa)).toEqual(["deny"]);
			expect(needsReview(call, pa)).toBe(true);
		}
	});

	test("a failed task is only dismissed (answering it is sending another task)", () => {
		const e = entry({ kind: "failed", answer: { via: "crewmate_task" } });
		expect(inPlaceValues(e)).toEqual(["dismiss"]);
		expect(needsReview(e)).toBe(false);
	});

	test("a card gives its plain values and sends the escalating ones to the chat", () => {
		const refused = entry({ answer: { via: "crewmate_action_answer", values: ["retry", "override"] } });
		expect(inPlaceValues(refused)).toEqual(["retry"]);
		expect(needsReview(refused)).toBe(true);
		const budget = entry({
			kind: "budget",
			answer: { via: "crewmate_action_answer", values: ["raise", "stop"] },
		});
		expect(inPlaceValues(budget)).toEqual(["stop"]);
		expect(needsReview(budget)).toBe(true);
		const addTrigger = entry({ answer: { via: "crewmate_action_answer", values: ["add", "skip"] } });
		expect(inPlaceValues(addTrigger)).toEqual(["skip"]);
	});

	test("a question, a secret and a free answer are answered in the chat", () => {
		expect(
			inPlaceValues(entry({ kind: "question", answer: { via: "crewmate_answer", values: ["a"] } })),
		).toEqual([]);
		const secret = entry({ answer: { via: "crewmate_action_answer", input: "secret" } });
		expect(inPlaceValues(secret)).toEqual([]);
		expect(needsReview(secret)).toBe(true);
	});
});

describe("the commands an answer sends", () => {
	test("allowing a held call names its pane, request and a command id, on the entry's server", async () => {
		const { calls, run } = recorder();
		const e = entry({
			kind: "approval",
			answer: { via: "agent_approve", req: "r1", values: ["allow", "deny"] },
		});
		await answerEntry("ssh:me@box", e, "allow", run);
		expect(calls).toHaveLength(1);
		expect(calls[0].cmd).toBe("agent_approve");
		expect(calls[0].args).toMatchObject({
			host: "ssh:me@box",
			pane: taskPane("c1", "t1"),
			req: "r1",
			allow: true,
			scope: "once",
		});
		expect(taskPane("c1", "t1")).toBe("crew:c1:t1");
		expect(typeof calls[0].args.command_id).toBe("string");
	});

	test("an answer is bound to the call the row showed", async () => {
		const { calls, run } = recorder();
		const e = entry({
			kind: "approval",
			answer: { via: "agent_approve", req: "r3", values: ["allow", "deny"] },
		});
		const pa = {
			req: "r3",
			tool_name: "Bash",
			tool_input: { command: "ls" },
			pane_key: "crew:c1:t1",
			action_hash: "h1",
		};
		await answerEntry("", e, "allow", run, pa);
		expect(calls[0].args.action_hash).toBe("h1");
	});

	test("deny sends allow false; the local server sends no host", async () => {
		const { calls, run } = recorder();
		const e = entry({
			kind: "approval",
			answer: { via: "agent_approve", req: "r2", values: ["allow", "deny"] },
		});
		await answerEntry("", e, "deny", run);
		expect(calls[0].args.allow).toBe(false);
		expect("host" in calls[0].args).toBe(false);
	});

	test("a card answer is crewmate_action_answer for its task with the value", async () => {
		const { calls, run } = recorder();
		await answerEntry(
			"",
			entry({ answer: { via: "crewmate_action_answer", values: ["retry"] } }),
			"retry",
			run,
		);
		expect(calls[0]).toMatchObject({
			cmd: "crewmate_action_answer",
			args: { id: "c1", task: "t1", value: "retry", attachments: [] },
		});
	});

	test("dismissing a failed task is crew_attention_dismiss, not a new task", async () => {
		const { calls, run } = recorder();
		await answerEntry("", entry({ kind: "failed", answer: { via: "crewmate_task" } }), "dismiss", run);
		expect(calls).toEqual([{ cmd: "crew_attention_dismiss", args: { id: "c1", task: "t1" } }]);
	});

	test("cancelling sends crewmate_cancel for that task", async () => {
		const { calls, run } = recorder();
		await cancelTask("", "c1", "t9", run);
		expect(calls[0]).toMatchObject({ cmd: "crewmate_cancel", args: { id: "c1", task: "t9" } });
	});
});

// A question to an end user of an app (#1394) is theirs to answer: the row says whom it waits for and has no button, not even
// "Review". The entries are what real hostd listed (`testdata/crew/crew_attention_end_user.json`).
describe("a card that waits for an end user", () => {
	const listed = parseAttention(
		JSON.parse(
			readFileSync(
				join(import.meta.dir, "../../../../../../testdata/crew/crew_attention_end_user.json"),
				"utf8",
			),
		),
	);

	test("hostd's entry names the end user and gives the team nothing to answer with", () => {
		const [e] = listed;
		expect(e.actionKind).toBe("choose");
		expect(e.forEndUser).toMatchObject({ kind: "end_user", name: "Eduardo", via: "Koatla" });
		expect(inPlaceValues(e)).toEqual([]);
		expect(needsReview(e)).toBe(false);
	});

	test("the same card without the end user is Review, as a choice always was", () => {
		const { forEndUser, ...plain } = listed[0];
		expect(forEndUser).toBeDefined();
		expect(needsReview(plain)).toBe(true);
	});
});

// A tool that keeps being refused (#1233), on the entry a real hostd listed: retry and skip are answered from the list.
describe("a tool that keeps being refused", () => {
	const listed = (file: string) =>
		parseAttention(
			JSON.parse(readFileSync(join(import.meta.dir, "../../../../../../testdata/crew", file), "utf8")),
		);

	test("hostd's entry says what it needs and takes retry or skip", async () => {
		const [e] = listed("crew_attention_needs.json");
		expect(e.kind).toBe("needs");
		expect(e.need).toMatchObject({ kind: "rule", what: "no-push" });
		expect(inPlaceValues(e)).toEqual(["retry", "skip"]);
		expect(needsReview(e)).toBe(false);
		for (const value of ["retry", "skip"]) {
			const { calls, run } = recorder();
			await answerEntry("", e, value, run);
			expect(calls).toEqual([
				{ cmd: "crew_task_unblock", args: { id: "crewmate-1", task: "t-refused", skip: value === "skip" } },
			]);
		}
	});

	test("a card nobody could be told about carries why", () => {
		const [e] = listed("crew_attention_unreached.json");
		expect(e.unreached).toMatchObject([{ channel: "telegram", state: "failed", reason: "blocked" }]);
	});
});
