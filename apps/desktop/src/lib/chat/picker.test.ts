// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The picker's list and choice (atlas#1544, amendment 1 §A). */
import { describe, expect, test } from "bun:test";
import { choices, isStart, modelLabel, select, startOf, type Engine } from "./picker.ts";

const low = { id: "low", name: "Low" };
const engines: Engine[] = [
	{
		id: "a",
		name: "Alpha",
		state: "ready",
		models: [
			{ id: "x/opus", name: "Opus", efforts: [low], fast: true },
			{ id: "y/opus", name: "Opus" },
			{ id: "sonnet", name: "Sonnet", efforts: [low] },
		],
	},
	{ id: "b", name: "Beta", state: "ready", models: [{ id: "gpt", name: "GPT" }] },
	{ id: "c", name: "Gamma", state: "signed_out", models: [{ id: "old", name: "Old" }] },
];

describe("picker", () => {
	test("the rail's engine only; a search covers every usable engine", () => {
		expect(choices(engines, "b", "").map((c) => c.model.id)).toEqual(["gpt"]);
		expect(choices(engines, "b", "alp son").map((c) => c.model.id)).toEqual(["sonnet"]);
		expect(choices(engines, "c", "old")).toEqual([]);
	});

	test("the full id shows only where two names collide", () => {
		expect(choices(engines, "a", "").map((c) => c.showId)).toEqual([true, true, false]);
	});

	test("effort and speed stay only where the model takes them", () => {
		const [opus, other, sonnet] = engines[0]!.models as [never, never, never];
		const held = { engine: "a", model: "x/opus", effort: "low", fast: true };
		expect(select(held, engines[0]!, opus)).toEqual(held);
		expect(select(held, engines[0]!, other)).toEqual({ engine: "a", model: "y/opus" });
		expect(select(held, engines[0]!, sonnet)).toEqual({ engine: "a", model: "sonnet", effort: "low" });
	});
});

describe("the person's own settings", () => {
	const claude: Engine = {
		id: "claude",
		name: "Claude Code",
		state: "ready",
		starts: { model: "claude-haiku-5-5", effort: "low" },
		models: [
			{ id: "default", name: "Default (recommended)", resolved: "claude-opus-5-6" },
			{ id: "opus", name: "Opus 5.6", resolved: "claude-opus-5-6" },
			{ id: "haiku", name: "Haiku 5.5", resolved: "claude-haiku-5-5", efforts: [low] },
		],
	};
	const ids = (e: Engine) => choices([e], e.id, "").map((c) => c.model.id);

	test("the model they set up is first, marked, and what a new chat says it runs", () => {
		expect(ids(claude)).toEqual(["haiku", "opus"]);
		expect(claude.models.filter((x) => isStart(claude, x)).map((x) => x.id)).toEqual(["haiku"]);
		const start = startOf(claude);
		expect(start).toEqual({ engine: "claude", model: "haiku", effort: "low" });
		expect(modelLabel(claude.models, start.model)).toBe("Claude Haiku 5.5");
	});

	test("one the engine does not list is offered all the same; with none known nothing is invented", () => {
		const own = { ...claude, starts: { model: "team/router" } };
		expect(ids(own)).toEqual(["team/router", "opus", "haiku"]);
		expect(startOf(own)).toEqual({ engine: "claude", model: "team/router" });
		const unknown = { ...claude, starts: {} };
		expect(ids(unknown)).toEqual(["default", "opus", "haiku"]);
		expect(startOf(unknown)).toEqual({ engine: "claude", model: "" });
	});

	test("going to another engine's model takes that engine's effort, not the one held", () => {
		const held = { engine: "a", model: "sonnet", effort: "high" };
		expect(select(held, claude, claude.models[2]!)).toEqual({
			engine: "claude",
			model: "haiku",
			effort: "low",
		});
		expect(select(held, claude, claude.models[1]!)).toEqual({ engine: "claude", model: "opus" });
	});
});
