// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { tauriMock } from "../../../../test/tauri.ts";

// #1315: a call another person answered first stays on this desktop as a resolved card: "Answered by Ana · 12:00 · Telegram · Allowed".
// The event is the one hostd really sends (testdata/crew/approval_done_answered_by.json, written by its own test).
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ApprovalPrompt } = await import("./ApprovalPrompt.svelte");
const { answeredByOther } = await import("./answeredBy.ts");
const { default: ApprovalRow } = await import("../run/ApprovalRow.svelte");

const event = JSON.parse(
	readFileSync(
		new URL("../../../../../../testdata/crew/approval_done_answered_by.json", import.meta.url),
		"utf8",
	),
);

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

describe("what hostd says about a call somebody answered", () => {
	test("another person's answer becomes the line the card keeps", () => {
		expect(answeredByOther(event)).toEqual({
			req: "req-1",
			answer: { allow: true, scope: "once", at: 1772452800 * 1000, by: "Ana", device: "telegram" },
		});
	});

	test("a denial, a timeout and an answer with nobody named are not 'answered by'", () => {
		expect(answeredByOther({ ...event, decision: "deny" }).answer.allow).toBe(false);
		expect(
			answeredByOther({ ...event, decision: "timeout", source: "timeout", answered_by: undefined }),
		).toBeNull();
		expect(answeredByOther({ ...event, answered_by: undefined })).toBeNull();
		expect(answeredByOther({ ev: "agent_approval", req: "r" })).toBeNull();
	});
});

describe("the card another person answered", () => {
	test("reads who answered, when, and what they decided, in one line", () => {
		const target = document.createElement("div");
		document.body.append(target);
		const approval = {
			req: "req-1",
			pane_key: "crew:crewmate-1:task-1",
			tool_name: "Bash",
			tool_input: { command: "ls" },
		};
		const answered = answeredByOther(event).answer;
		const app = flushSync(() =>
			mount(ApprovalPrompt, {
				target,
				props: { approval, name: "Pat", answered, onanswer: () => {}, hostKey: "" },
			}),
		);
		done = () => (unmount(app), target.remove());
		const line = target.querySelector(".approval-answered").textContent.trim();
		expect(line).toMatch(/^Answered by Ana · .+ · Telegram · Allowed$/);
		// It is a resolved card: nothing left to press.
		expect(target.querySelector("button")).toBeNull();
	});
});

describe("the line a call keeps in the thread once another person answered it", () => {
	test("names who answered instead of 'by you'", () => {
		const target = document.createElement("div");
		document.body.append(target);
		const answered = answeredByOther(event).answer;
		const row = (by) =>
			flushSync(() =>
				mount(ApprovalRow, {
					target,
					props: {
						tool: "Bash",
						decision: "allow",
						source: "person",
						at: answered.at,
						by,
						device: answered.device,
					},
				}),
			);
		const app = row(answered.by);
		done = () => (unmount(app), target.remove());
		expect(target.textContent.replace(/\s+/g, " ").trim()).toMatch(
			/^Answered by Ana · .+ · Telegram · Allowed · Bash$/,
		);
		expect(target.textContent).not.toContain("by you");
	});

	test("an answer given on this desktop still reads 'by you'", () => {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(ApprovalRow, {
				target,
				props: { tool: "Bash", decision: "allow", source: "person", at: 1772452800000 },
			}),
		);
		done = () => (unmount(app), target.remove());
		expect(target.textContent).toContain("by you");
		expect(target.textContent).not.toContain("Answered by");
	});
});
