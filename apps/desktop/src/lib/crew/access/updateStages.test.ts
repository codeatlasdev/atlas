// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import {
	applyUpdateLine,
	finishStages,
	initialStages,
	outcomeOf,
	stagesOf,
	startCheck,
	visibleLine,
} from "./updateStages.ts";

const fold = (rollback: boolean, lines: string[]) => lines.reduce(applyUpdateLine, initialStages(rollback));
const states = (p) => stagesOf(p).map((s) => `${s.id}:${s.state}`);

describe("the stages of an update", () => {
	test("a download ticks off as the swap starts, and the check is the desktop's own last stage", () => {
		let p = fold(false, ["▸ Staging atlas 1.5.0 (x86_64) on srv", "step: download"]);
		expect(states(p)).toEqual(["fetch:active", "install:pending", "check:pending"]);
		expect(stagesOf(p)[0].label).toBe("Downloading the release");
		p = applyUpdateLine(p, "step: swap");
		expect(states(p)).toEqual(["fetch:done", "install:active", "check:pending"]);
		p = startCheck(p);
		expect(states(p)).toEqual(["fetch:done", "install:done", "check:active"]);
		expect(states(finishStages(p))).toEqual(["fetch:done", "install:done", "check:done"]);
	});

	test("an uploaded binary says Uploading", () => {
		const p = fold(false, ["step: upload"]);
		expect(stagesOf(p)[0].label).toBe("Uploading the binary");
	});

	test("a rollback has no fetch: it restores, then checks", () => {
		let p = fold(true, ["step: restore", "step: swap"]);
		expect(states(p)).toEqual(["install:active", "check:pending"]);
		expect(stagesOf(p)[0].label).toBe("Restoring the previous version");
		expect(states(finishStages(startCheck(p)))).toEqual(["install:done", "check:done"]);
	});

	test("lines that are not markers change nothing, and markers stay out of the raw log", () => {
		const p = initialStages(false);
		expect(applyUpdateLine(p, "downloading 40%")).toBe(p);
		expect(applyUpdateLine(p, "step: something_new")).toBe(p);
		expect(visibleLine("step: swap")).toBe("");
		expect(visibleLine("outcome: down")).toBe("");
		expect(visibleLine("atlas on srv updated  ")).toBe("atlas on srv updated");
	});

	test("how a swap ended is read from the outcome line, never from the translated error", () => {
		expect(outcomeOf(["step: swap", "outcome: rolled_back"])).toBe("rolled_back");
		expect(outcomeOf(["outcome: down"])).toBe("down");
		expect(outcomeOf(["The new binary did not bring hostd up", "step: swap"])).toBeNull();
	});
});
