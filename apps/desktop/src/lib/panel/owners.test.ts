// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { culprit, memoryParts, ownerName, pastRuns } from "./owners.ts";

const GB = 1 << 30;
const owner = (name: string, kind = "app", mem = GB, cpu = 0) => ({ name, kind, mem, cpu, stop: null });

// Regression: alpha.32 named programs by process ("com.apple.WebKit.WebContent").
test("a program is said by a name a person knows, never a bundle id", () => {
	const names = [
		owner("com.apple.WebKit.WebContent"),
		owner("com.apple.Safari.SafeBrowsing.Service"),
		owner("zsh", "agent"),
		owner("omp", "agent"),
		owner("other"),
		owner("Google Chrome"),
	].map(ownerName);
	expect(names).toEqual([
		"Web pages",
		"Service",
		"Terminal",
		"omp",
		"Other programs (small)",
		"Google Chrome",
	]);
});

describe("memory as one whole", () => {
	const owners = [owner("omp", "agent", 6 * GB), owner("web", "service", 2 * GB), owner("Chrome", "app", GB)];
	const sum = (xs) => xs.reduce((a, s) => a + s.width, 0);

	test("who holds each part, what nobody claims and what is free fill the computer exactly", () => {
		const m = memoryParts(owners, 16 * GB, 25);
		expect(m.segments.map((s) => [s.kind, s.bytes / GB])).toEqual([
			["agent", 6],
			["service", 2],
			["app", 1],
			["system", 3],
			["free", 4],
		]);
		expect(sum(m.segments)).toBeCloseTo(100);
		expect(m.segments[0].width).toBeCloseTo((6 / 16) * 100);
		expect(m.swapped).toBe(false);
	});

	// The owner's picture: one agent "using" 30 GB of a 24 GB computer (compressed and swapped pages).
	test("owners that hold more than the memory in use share the used part, never past the bar", () => {
		const m = memoryParts([owner("omp", "agent", 30 * GB), owner("Chrome", "app", 3 * GB)], 24 * GB, 9);
		expect(m.swapped).toBe(true);
		expect(sum(m.segments)).toBeCloseTo(100);
		expect(m.segments.at(-1)).toMatchObject({ kind: "free", width: 9 });
		expect(m.segments[0].width).toBeCloseTo((30 / 33) * 91);
	});

	test("without the machine's total there is no free part, only who holds what", () => {
		const m = memoryParts(owners, null, null);
		expect(m.segments.map((s) => s.kind)).toEqual(["agent", "service", "app"]);
		expect(sum(m.segments)).toBeCloseTo(100);
		expect(memoryParts([], null, null).segments).toEqual([]);
	});
});

describe("the program to act on", () => {
	const owners = [
		owner("Atlas", "atlas", 9 * GB, 900),
		owner("other", "app", 8 * GB, 800),
		owner("omp", "agent", 6 * GB, 10),
		owner("Xcode", "app", GB, 400),
	];
	test("is the heaviest of what is short, never Atlas or the fold of small programs", () => {
		expect(culprit({ short: "memory", known: true, owners }).name).toBe("omp");
		expect(culprit({ short: "load", known: true, owners }).name).toBe("Xcode");
		expect(culprit({ short: null, known: true, owners })).toBeNull();
		expect(culprit({ short: "memory", known: true, owners: [owners[0]] })).toBeNull();
	});
});

// Regression: the history listed jobs as "128", "129" (labels agents pass as `--label`).
test("past runs leave out labels that are only a number, longest first", () => {
	const run = (label: string, avg_s: number) => ({
		label,
		avg_s,
		secs: [avg_s],
		last_s: avg_s,
		max_s: avg_s,
	});
	const history = [
		run("128", 90),
		run("#129", 80),
		run("check:clippy", 20),
		run("200-s1", 6),
		run("check:nextest", 60),
	];
	expect(pastRuns(history).map((h) => h.label)).toEqual(["check:nextest", "check:clippy", "200-s1"]);
	expect(pastRuns(history, 1)).toHaveLength(1);
});
