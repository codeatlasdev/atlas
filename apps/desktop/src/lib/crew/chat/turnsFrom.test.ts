// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { inputOf } from "./turns.ts";

const task = (extra) => ({
	id: "t1",
	ts: 1,
	source: "agent",
	state: "done",
	prompt: "Which branch?",
	...extra,
});

// The crew chat drew another agent's task as the person's own message.
test("a task another agent wrote is its own, never under the person's name", () => {
	const from = { kind: "agent", name: "web/codex", engine: "codex" };
	const { sent } = inputOf(task({ from }), { author: "Ana" });
	expect(sent).toMatchObject({ text: "Which branch?", from });
	expect(sent.author).toBeUndefined();
});
