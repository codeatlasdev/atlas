// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The picker's list and choice (atlas#1544, amendment 1 §A). */
import { describe, expect, test } from "bun:test";
import { choices, select, type Engine } from "./picker.ts";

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
