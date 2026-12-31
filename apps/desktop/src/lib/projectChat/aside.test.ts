// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A question beside the turn: what hostd pushes is what is shown, and nothing of it is the conversation's.
import { expect, test } from "bun:test";
import { exchanges, placed } from "./aside.ts";
import { Conversation } from "./conversation.ts";

const aside = (id, over = {}) => ({
	id,
	topic: id,
	question: `${id}?`,
	answer: "",
	state: "running",
	asked_ms: 1,
	...over,
});

test("a push takes the place of what was known of its question; a new one goes last", () => {
	const list = placed([aside("a"), aside("b")], aside("a", { state: "done", answer: "yes" }));
	expect(list.map((a) => [a.id, a.answer])).toEqual([
		["a", "yes"],
		["b", ""],
	]);
	expect(placed(list, aside("c")).map((a) => a.id)).toEqual(["a", "b", "c"]);
});

test("an exchange keeps its questions together, and one asked again after a failure is there once", () => {
	const list = [
		aside("a", { state: "done", answer: "one" }),
		aside("b", { state: "done" }),
		aside("c", { topic: "a", question: "why?", state: "failed" }),
		aside("d", { topic: "a", question: "why?", state: "done", answer: "because" }),
		aside("e", { topic: "b", question: "and?", state: "failed" }),
	];
	expect(exchanges(list).map((x) => x.map((a) => a.id))).toEqual([
		["a", "d"],
		["b", "e"],
	]);
});

function chat(answers = {}) {
	const calls = [];
	let changes = 0;
	const c = new Conversation(
		"c",
		async (cmd, args) => {
			calls.push([cmd, args]);
			return answers[cmd]?.(args) ?? {};
		},
		{ error: (e) => `no: ${e.code}`, offline: () => false, turnFailed: () => "", trustFirst: () => "" },
		() => changes++,
		{ getItem: () => null, setItem() {}, removeItem() {} },
	);
	return { c, calls, changes: () => changes };
}

test("a question is there at once, follows its pushes and never becomes a turn", async () => {
	const reply = Promise.withResolvers();
	const { c, calls } = chat({ chat_aside: () => reply.promise });
	const kept = c.ask("q1", "why a float?");
	expect(c.asides.map((a) => [a.question, a.state])).toEqual([["why a float?", "waiting"]]);
	// The answer may come before the reply of the command that asked: the older reply does not undo it.
	c.push({ ev: "chat_aside", conversation: "c", aside: aside("q1", { state: "done", answer: "rounding" }) });
	c.push({ ev: "chat_aside", conversation: "other", aside: aside("q9") });
	reply.resolve({ aside: aside("q1") });
	expect((await kept).answer).toBe("rounding");
	expect(c.asides.map((a) => [a.id, a.answer])).toEqual([["q1", "rounding"]]);
	expect(c.turns).toEqual([]);
	await c.ask("q2", "and here?", "q1").catch(() => {});
	expect(calls.at(-1)).toEqual([
		"chat_aside",
		{ conversation: "c", id: "q2", question: "and here?", after: "q1" },
	]);
});

test("a refusal is told on the question, not over the conversation", async () => {
	const { c } = chat({
		chat_aside: () => {
			throw { code: "chat.folder_not_trusted" };
		},
	});
	const kept = await c.ask("q1", "why?");
	expect([kept.state, kept.why, c.error]).toEqual(["failed", "no: chat.folder_not_trusted", undefined]);
});
