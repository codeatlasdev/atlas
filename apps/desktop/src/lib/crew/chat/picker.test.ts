// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";

const { crewPicker, pickerChange } = await import("./picker.ts");

const mate = {
	id: "c1",
	name: "Ada",
	agent: "claude",
	engine: {
		kind: "claude",
		model: "opus",
		thinking: "high",
		thinking_levels: ["low", "high"],
		accounts: ["a"],
	},
};

describe("the engine and effort in the crew's picker", () => {
	test("offers the engines the server has ready and only the levels the crewmate's engine takes", () => {
		const { engines, selection } = crewPicker(mate, ["codex"]);
		expect(engines.map((e) => e.id)).toEqual(["claude", "codex"]);
		expect(engines[0].models[0].efforts.map((e) => e.id)).toEqual(["low", "high"]);
		expect(engines[1].models[0].efforts).toBeUndefined();
		expect(selection).toEqual({ engine: "claude", model: "opus", effort: "high" });
	});

	test("a remote engine has no picker", () => {
		expect(crewPicker({ ...mate, agent: "agui", engine: { kind: "agui" } }, ["claude"])).toBeUndefined();
	});

	test("another level keeps the rest of the engine's settings", () => {
		const patch = pickerChange(mate, { engine: "claude", model: "opus", effort: "low" });
		expect(patch.engine).toMatchObject({ kind: "claude", model: "opus", thinking: "low", accounts: ["a"] });
	});

	test("another engine starts from its own defaults", () => {
		expect(pickerChange(mate, { engine: "codex", model: "" })).toEqual({
			agent: "codex",
			engine: { kind: "codex" },
		});
	});

	test("choosing what already runs changes nothing", () => {
		expect(pickerChange(mate, { engine: "claude", model: "opus", effort: "high" })).toBeUndefined();
	});
});
