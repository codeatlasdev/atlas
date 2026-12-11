// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import {
	bpsToMb,
	coresToPct,
	hasResources,
	holdFromText,
	mbToBps,
	pctToCores,
	slowedPercent,
} from "./resources.ts";

describe("limits typed by a person become what hostd takes", () => {
	test("cores are percent of one core, and an empty box is no cap", () => {
		expect(coresToPct("2")).toBe(200);
		expect(coresToPct("1,5")).toBe(150);
		expect(coresToPct("0.1")).toBe(10);
		expect(coresToPct("")).toBe(0);
		expect(coresToPct("many")).toBeNull();
		expect(coresToPct("-1")).toBeNull();
		expect(pctToCores(250)).toBe("2.5");
		expect(pctToCores(undefined)).toBe("");
	});

	test("megabytes per second are bytes per second", () => {
		expect(mbToBps("50")).toBe(50 * 1024 * 1024);
		expect(mbToBps("0.5")).toBe(512 * 1024);
		expect(mbToBps("")).toBe(0);
		expect(mbToBps("fast")).toBeNull();
		expect(bpsToMb(50 * 1024 * 1024)).toBe("50");
		expect(bpsToMb(undefined)).toBe("");
	});

	test("the hold is whole minutes, 0 for no limit, and empty takes the setting off", () => {
		expect(holdFromText("45")).toBe(45);
		expect(holdFromText("0")).toBe(0);
		expect(holdFromText("")).toBe(-1);
		expect(holdFromText("1441")).toBeNull();
		expect(holdFromText("1.5")).toBeNull();
	});

	test("the share of slowed time is a whole percent", () => {
		expect(slowedPercent(0.126)).toBe(13);
		expect(slowedPercent(0)).toBe(0);
	});
});

describe("a server shows the controls only when hostd has them", () => {
	test("crew_resources in info.caps", () => {
		expect(hasResources(["crew_limits", "crew_resources"])).toBe(true);
		expect(hasResources(["crew_limits"])).toBe(false);
		expect(hasResources(undefined)).toBe(false);
	});
});
